use super::*;

// ------------------------------------------------------------------ gathering

/// Everything known about one run, from the log and the runs database.
#[derive(Debug, Clone)]
pub(super) struct RunAcc {
    pub(super) id: String,
    pub(super) client: Option<String>,
    pub(super) started: Option<String>,
    /// From `RunEnded` or the runs database.
    pub(super) ended: Option<String>,
    pub(super) first_ts: Option<String>,
    pub(super) last_ts: Option<String>,
    /// Sequence numbers of its live (not stubbed) log entries.
    pub(super) seqs: Vec<u64>,
    /// Bytes its log entries would free as stubs.
    pub(super) log_savings: u64,
    pub(super) in_db: bool,
}

impl RunAcc {
    fn new(id: &str) -> Self {
        Self {
            id: id.to_string(),
            client: None,
            started: None,
            ended: None,
            first_ts: None,
            last_ts: None,
            seqs: Vec::new(),
            log_savings: 0,
            in_db: false,
        }
    }
}

/// Runs seen in the log or the runs database, in order of first appearance.
pub(super) fn gather(config: &AppConfig, lines: &[LogLine]) -> Result<Vec<RunAcc>> {
    let mut runs: Vec<RunAcc> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut slot = |runs: &mut Vec<RunAcc>, id: &str| -> usize {
        *index.entry(id.to_string()).or_insert_with(|| {
            runs.push(RunAcc::new(id));
            runs.len() - 1
        })
    };
    for l in lines.iter().filter(|l| !l.entry.pruned) {
        let Ok(event) = serde_json::from_value::<AiEvent>(l.entry.event.clone()) else {
            continue;
        };
        let i = slot(&mut runs, event_run_id(&event));
        let r = &mut runs[i];
        let ts = &l.entry.ts;
        r.first_ts.get_or_insert_with(|| ts.clone());
        r.last_ts = Some(ts.clone());
        r.seqs.push(l.entry.seq);
        // A stub keeps the line minus the event: `null` and `,"pruned":true`.
        r.log_savings += (l.entry.event.to_string().len() as u64).saturating_sub(18);
        match event {
            AiEvent::RunStarted { client, .. } => {
                r.client = Some(client);
                r.started = Some(ts.clone());
            }
            AiEvent::RunEnded { .. } => {
                r.ended.get_or_insert_with(|| ts.clone());
            }
            _ => {}
        }
    }
    if ai_dir(config).join("runs.db").exists() {
        let store = AiStore::open(config)?;
        for rec in store.list_runs(false, i64::MAX as usize)? {
            let i = slot(&mut runs, &rec.id);
            let r = &mut runs[i];
            r.in_db = true;
            r.client.get_or_insert(rec.client);
            r.started.get_or_insert(rec.started);
            if r.ended.is_none() {
                r.ended = rec.ended;
            }
        }
    }
    Ok(runs)
}

pub(super) fn parse_ts(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

/// A run id that is safe to use as a directory name.
fn safe_name(id: &str) -> bool {
    !id.is_empty() && id != "." && id != ".." && !id.contains(['/', '\\', '\0'])
}

/// Whether something is listening on the run's control socket.
#[cfg(unix)]
fn is_live(ai: &Path, id: &str) -> bool {
    safe_name(id)
        && std::os::unix::net::UnixStream::connect(control_client::socket_path(ai, id)).is_ok()
}

#[cfg(not(unix))]
fn is_live(_ai: &Path, _id: &str) -> bool {
    false
}

/// When a run ended, or `None` while it is active.
fn ended_at(r: &RunAcc, ai: &Path, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    if is_live(ai, &r.id) {
        return None;
    }
    if let Some(e) = &r.ended {
        return Some(parse_ts(e).unwrap_or(now));
    }
    // Abandoned: no end recorded, no socket, and old. Its last sign of life is its end.
    let began = parse_ts(r.started.as_deref().or(r.first_ts.as_deref())?)?;
    if now - began > Duration::hours(ABANDONED_AFTER_HOURS) {
        let last = r.last_ts.as_deref().and_then(parse_ts).unwrap_or(began);
        return Some(last.max(began));
    }
    None
}

// ------------------------------------------------------------------ planning

/// A plan plus what executing it needs.
pub(super) struct Prepared {
    pub(super) plan: PrunePlan,
    pub(super) chosen: Vec<RunAcc>,
    /// What each chosen run owns on disk, parallel to `chosen`.
    pub(super) footprints: Vec<Footprint>,
    /// Log entries to stub (empty unless `what.audit`).
    pub(super) stub_seqs: HashSet<u64>,
    pub(super) what: PruneWhat,
}

/// Files and directories of one run that a prune removes.
pub(super) struct Footprint {
    pub(super) casts: Vec<PathBuf>,
    pub(super) cast_bytes: u64,
    pub(super) backups: Option<PathBuf>,
    pub(super) backup_bytes: u64,
    pub(super) changes: Option<PathBuf>,
    pub(super) changes_bytes: u64,
}

fn run_dir(root: PathBuf, id: &str) -> Option<PathBuf> {
    let p = root.join(id);
    (safe_name(id) && p.is_dir()).then_some(p)
}

fn footprint(config: &AppConfig, id: &str, others: &[RunAcc], what: &PruneWhat) -> Footprint {
    let ai = ai_dir(config);
    let mut casts = Vec::new();
    if what.recordings {
        // `ai-<run>-<call>.cast`: another run whose id extends this one would match too.
        let own = safe_part(id);
        let longer: Vec<String> = others
            .iter()
            .map(|o| safe_part(&o.id))
            .filter(|o| o.len() > own.len() && o.starts_with(&format!("{own}-")))
            .map(|o| format!("ai-{o}-"))
            .collect();
        casts = run_casts(config, id)
            .into_iter()
            .filter(|p| {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                !longer.iter().any(|l| name.starts_with(l.as_str()))
            })
            .collect();
    }
    let backups = what
        .backups
        .then(|| run_dir(ai.join("backups"), id))
        .flatten();
    let changes = what
        .audit
        .then(|| run_dir(ai.join("changes"), id))
        .flatten();
    Footprint {
        cast_bytes: casts.iter().map(|p| file_len(p)).sum(),
        backup_bytes: backups.as_deref().map(tree_size).unwrap_or(0),
        changes_bytes: changes.as_deref().map(tree_size).unwrap_or(0),
        casts,
        backups,
        changes,
    }
}

pub(super) fn all_casts(config: &AppConfig) -> Vec<PathBuf> {
    std::fs::read_dir(recordings_dir(config))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let n = e.file_name();
            let n = n.to_string_lossy();
            n.starts_with("ai-") && n.ends_with(".cast") && e.path().is_file()
        })
        .map(|e| e.path())
        .collect()
}

/// Resolve a full id or a unique prefix among known runs.
fn resolve<'a>(runs: &'a [RunAcc], wanted: &str) -> Result<&'a RunAcc> {
    if let Some(r) = runs.iter().find(|r| r.id == wanted) {
        return Ok(r);
    }
    let mut m = runs
        .iter()
        .filter(|r| !wanted.is_empty() && r.id.starts_with(wanted));
    match (m.next(), m.next()) {
        (Some(r), None) => Ok(r),
        (None, _) => anyhow::bail!("no run '{wanted}' in the audit log or the runs database"),
        _ => anyhow::bail!("run id '{wanted}' is ambiguous"),
    }
}

pub(super) fn prepare(
    config: &AppConfig,
    req: &PruneRequest,
    lines: &[LogLine],
    now: DateTime<Utc>,
) -> Result<Prepared> {
    let wipe = req.mode == PruneMode::Wipe;
    if wipe && req.selection != PruneSelection::All {
        anyhow::bail!("a wipe removes everything: select all runs");
    }
    // A wipe takes everything, whatever `what` says.
    let what = if wipe {
        PruneWhat::default()
    } else {
        req.what.clone()
    };
    let ai = ai_dir(config);
    let mut runs = gather(config, lines)?;
    runs.sort_by_key(|r| {
        r.started
            .as_deref()
            .and_then(parse_ts)
            .unwrap_or(DateTime::<Utc>::MAX_UTC)
    });

    let ended: Vec<Option<DateTime<Utc>>> = runs.iter().map(|r| ended_at(r, &ai, now)).collect();
    let mut skipped_active = Vec::new();
    let mut picked: Vec<usize> = Vec::new();
    match &req.selection {
        PruneSelection::All => {
            for (i, e) in ended.iter().enumerate() {
                if e.is_some() {
                    picked.push(i);
                } else {
                    skipped_active.push(runs[i].id.clone());
                }
            }
        }
        PruneSelection::OlderThan { days } => {
            let cutoff = now - Duration::days(i64::from(*days));
            for (i, e) in ended.iter().enumerate() {
                match e {
                    Some(t) if *t < cutoff => picked.push(i),
                    None if runs[i]
                        .started
                        .as_deref()
                        .and_then(parse_ts)
                        .is_some_and(|s| s < cutoff) =>
                    {
                        skipped_active.push(runs[i].id.clone());
                    }
                    _ => {}
                }
            }
        }
        PruneSelection::Runs { ids } => {
            let mut seen = HashSet::new();
            for wanted in ids {
                let id = resolve(&runs, wanted)?.id.clone();
                let i = runs
                    .iter()
                    .position(|r| r.id == id)
                    .context("run vanished")?;
                if !seen.insert(i) {
                    continue;
                }
                if ended[i].is_some() {
                    picked.push(i);
                } else {
                    skipped_active.push(id);
                }
            }
            picked.sort_unstable();
        }
    }

    let chosen: Vec<RunAcc> = picked.iter().map(|&i| runs[i].clone()).collect();
    let mut pruned = Vec::with_capacity(chosen.len());
    let (mut entries, mut recordings, mut bytes) = (0u64, 0u64, 0u64);
    let mut stub_seqs = HashSet::new();
    let mut footprints = Vec::with_capacity(chosen.len());
    for r in &chosen {
        let fp = footprint(config, &r.id, &runs, &what);
        let n = if what.audit { r.seqs.len() as u64 } else { 0 };
        if what.audit {
            stub_seqs.extend(r.seqs.iter().copied());
            bytes += r.log_savings + fp.changes_bytes;
        }
        entries += n;
        recordings += fp.casts.len() as u64;
        bytes += fp.cast_bytes + fp.backup_bytes;
        pruned.push(PrunedRun {
            run_id: r.id.clone(),
            client: r.client.clone(),
            started: r.started.clone(),
            ended: r.ended.clone(),
            entries: n,
            recordings: fp.casts.len() as u64,
            backup_bytes: fp.backup_bytes,
        });
        footprints.push(fp);
    }
    let events = audit::events_path(config);
    if wipe {
        // Everything on disk, not just what the known runs account for.
        entries = lines.iter().filter(|l| !l.entry.pruned).count() as u64;
        let casts = all_casts(config);
        recordings = casts.len() as u64;
        bytes = file_len(&events)
            + file_len(&audit::anchor_path(config))
            + casts.iter().map(|p| file_len(p)).sum::<u64>()
            + tree_size(&ai.join("backups"))
            + tree_size(&ai.join("changes"))
            + file_len(&ai.join("runs.db"));
    }
    let archive_dir = (req.mode == PruneMode::Archive).then(|| {
        req.archive_dir
            .clone()
            .unwrap_or_else(|| default_archive_dir(&ai))
    });
    Ok(Prepared {
        plan: PrunePlan {
            runs: pruned,
            skipped_active,
            entries,
            recordings,
            bytes,
            log_bytes_before: file_len(&events),
            mode: req.mode,
            archive_dir,
        },
        chosen,
        footprints,
        stub_seqs,
        what,
    })
}

pub(super) fn default_archive_dir(ai: &Path) -> PathBuf {
    ai.join("archive")
        .join(chrono::Local::now().format("%Y%m%d-%H%M%S").to_string())
}

// ------------------------------------------------------------------ sizes

pub(super) fn file_len(p: &Path) -> u64 {
    std::fs::symlink_metadata(p).map(|m| m.len()).unwrap_or(0)
}

/// Total size of the files under `p`, symlinks not followed. Missing = 0.
pub(super) fn tree_size(p: &Path) -> u64 {
    let Ok(md) = std::fs::symlink_metadata(p) else {
        return 0;
    };
    if md.is_file() {
        return md.len();
    }
    if !md.is_dir() {
        return 0;
    }
    std::fs::read_dir(p)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| tree_size(&e.path()))
        .sum()
}
