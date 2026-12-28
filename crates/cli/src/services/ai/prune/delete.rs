use super::*;

// ------------------------------------------------------------------ applying

fn remove_file_if_exists(p: &Path) -> Result<()> {
    match std::fs::remove_file(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("remove {}", p.display())),
    }
}

fn remove_dir_if_exists(p: &Path) -> Result<()> {
    match std::fs::remove_dir_all(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("remove {}", p.display())),
    }
}

/// Stub the log, then remove recordings, backups, change records and database rows of the
/// chosen runs. The log goes first: it is the part that must stay consistent.
pub(super) fn apply_prune(config: &AppConfig, log: &mut LockedLog, prep: &Prepared) -> Result<()> {
    if prep.what.audit && !prep.stub_seqs.is_empty() {
        log.rewrite(&prep.stub_seqs)?;
    }
    for fp in &prep.footprints {
        for c in &fp.casts {
            remove_file_if_exists(c)?;
        }
        for d in fp.backups.iter().chain(fp.changes.iter()) {
            remove_dir_if_exists(d)?;
        }
    }
    if prep.what.runs_db && ai_dir(config).join("runs.db").exists() {
        let ids: Vec<String> = prep.chosen.iter().map(|r| r.id.clone()).collect();
        AiStore::open(config)?.delete_runs(&ids)?;
    }
    Ok(())
}

/// Remove every AI artifact; the audit key stays.
pub(super) fn apply_wipe(config: &AppConfig, log: &mut LockedLog) -> Result<()> {
    let ai = ai_dir(config);
    log.wipe()?;
    for c in all_casts(config) {
        remove_file_if_exists(&c)?;
    }
    remove_dir_if_exists(&ai.join("backups"))?;
    remove_dir_if_exists(&ai.join("changes"))?;
    if ai.join("runs.db").exists() {
        AiStore::open(config)?.delete_everything()?;
    }
    Ok(())
}

// ------------------------------------------------------------------ archive

#[derive(Serialize)]
struct ManifestRun<'a> {
    run_id: &'a str,
    client: Option<&'a str>,
    started: Option<&'a str>,
    ended: Option<&'a str>,
    entries: u64,
    seq_first: Option<u64>,
    seq_last: Option<u64>,
    recordings: u64,
    backup_bytes: u64,
}

#[derive(Serialize)]
struct Manifest<'a> {
    created_at: String,
    bssh_version: &'a str,
    mode: PruneMode,
    what: &'a PruneWhat,
    entries: u64,
    recordings: u64,
    runs: Vec<ManifestRun<'a>>,
}

fn create_private_dir(p: &Path) -> Result<()> {
    std::fs::create_dir_all(p).with_context(|| format!("create {}", p.display()))?;
    crate::config::enforce_secure_dir(p);
    Ok(())
}

fn write_synced(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o
        .open(path)
        .with_context(|| format!("create {}", path.display()))?;
    f.write_all(bytes)?;
    f.sync_all()
        .with_context(|| format!("sync {}", path.display()))
}

fn sync_dir(p: &Path) {
    #[cfg(unix)]
    if let Ok(d) = std::fs::File::open(p) {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = p;
}

/// Copy a tree without following symlinks, fsyncing every file and directory.
fn copy_tree(src: &Path, dst: &Path) -> Result<()> {
    create_private_dir(dst)?;
    for e in std::fs::read_dir(src).with_context(|| format!("read {}", src.display()))? {
        let e = e?;
        let to = dst.join(e.file_name());
        let ty = e.file_type()?;
        if ty.is_dir() {
            copy_tree(&e.path(), &to)?;
        } else if ty.is_file() {
            copy_file(&e.path(), &to)?;
        }
    }
    sync_dir(dst);
    Ok(())
}

fn copy_file(src: &Path, dst: &Path) -> Result<()> {
    let bytes = std::fs::read(src).with_context(|| format!("read {}", src.display()))?;
    write_synced(dst, &bytes)
}

/// Write the archive of everything `prep` will remove, and return its directory. The manifest
/// goes last, so a directory with a manifest is a complete archive.
pub(super) fn write_archive(
    config: &AppConfig,
    req: &PruneRequest,
    prep: &Prepared,
    lines: &[LogLine],
) -> Result<PathBuf> {
    let ai = ai_dir(config);
    let dir = std::path::absolute(
        req.archive_dir
            .clone()
            .unwrap_or_else(|| default_archive_dir(&ai)),
    )?;
    // Never inside what gets deleted.
    for doomed in [
        recordings_dir(config),
        ai.join("backups"),
        ai.join("changes"),
        audit::audit_dir(config),
    ] {
        let doomed = std::path::absolute(doomed)?;
        anyhow::ensure!(
            !dir.starts_with(&doomed),
            "the archive cannot live inside {}",
            doomed.display()
        );
    }
    anyhow::ensure!(
        !dir.join("manifest.json").exists() && !dir.join("events.jsonl").exists(),
        "{} already holds an archive",
        dir.display()
    );
    create_private_dir(&dir)?;

    // Original lines, byte for byte, so their hashes match the stubs and the anchor.
    if prep.what.audit {
        let mut text = String::new();
        for l in lines
            .iter()
            .filter(|l| prep.stub_seqs.contains(&l.entry.seq))
        {
            text.push_str(&l.text);
            text.push('\n');
        }
        write_synced(&dir.join("events.jsonl"), text.as_bytes())?;
    }
    for (r, fp) in prep.chosen.iter().zip(&prep.footprints) {
        if !fp.casts.is_empty() {
            create_private_dir(&dir.join("recordings"))?;
        }
        for c in &fp.casts {
            if let Some(name) = c.file_name() {
                copy_file(c, &dir.join("recordings").join(name))?;
            }
        }
        if let Some(b) = &fp.backups {
            copy_tree(b, &dir.join("backups").join(&r.id))?;
        }
        if let Some(c) = &fp.changes {
            copy_tree(c, &dir.join("changes").join(&r.id))?;
        }
    }
    for sub in ["recordings", "backups", "changes"] {
        sync_dir(&dir.join(sub));
    }

    let seq_range = |r: &RunAcc| (r.seqs.iter().min().copied(), r.seqs.iter().max().copied());
    let manifest = Manifest {
        created_at: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        bssh_version: env!("CARGO_PKG_VERSION"),
        mode: req.mode,
        what: &prep.what,
        entries: prep.plan.entries,
        recordings: prep.plan.recordings,
        runs: prep
            .chosen
            .iter()
            .zip(&prep.plan.runs)
            .map(|(r, p)| {
                let (first, last) = if prep.what.audit {
                    seq_range(r)
                } else {
                    (None, None)
                };
                ManifestRun {
                    run_id: &r.id,
                    client: r.client.as_deref(),
                    started: r.started.as_deref(),
                    ended: r.ended.as_deref(),
                    entries: p.entries,
                    seq_first: first,
                    seq_last: last,
                    recordings: p.recordings,
                    backup_bytes: p.backup_bytes,
                }
            })
            .collect(),
    };
    write_synced(
        &dir.join("manifest.json"),
        serde_json::to_string_pretty(&manifest)?.as_bytes(),
    )?;
    sync_dir(&dir);
    if let Some(parent) = dir.parent() {
        sync_dir(parent);
    }
    Ok(dir)
}
