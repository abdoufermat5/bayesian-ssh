use super::*;

/// Create a directory (and parents) with 0700 on unix.
pub(super) fn ensure_dir(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    crate::config::enforce_secure_dir(dir);
    Ok(())
}

/// How [`open_private`] positions writes.
#[derive(Clone, Copy)]
pub(super) enum WriteMode {
    Append,
    Overwrite,
}

pub(super) fn open_private(path: &Path, mode: WriteMode) -> Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true).create(true);
    match mode {
        WriteMode::Append => o.append(true),
        WriteMode::Overwrite => o.write(true),
    };
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let f = o
        .open(path)
        .with_context(|| format!("open {}", path.display()))?;
    crate::config::enforce_secure_file(path);
    Ok(f)
}

/// Last non-empty line of a file, read from the end.
pub(super) fn last_line(f: &mut std::fs::File) -> Result<Option<String>> {
    let len = f.metadata()?.len();
    let mut chunk = 8192u64;
    loop {
        let start = len.saturating_sub(chunk);
        f.seek(SeekFrom::Start(start))?;
        let mut buf = Vec::new();
        f.take(len - start).read_to_end(&mut buf)?;
        let text = String::from_utf8_lossy(&buf);
        let trimmed = text.trim_end_matches(['\n', '\r']);
        if trimmed.is_empty() {
            return Ok(None);
        }
        if let Some(i) = trimmed.rfind('\n') {
            return Ok(Some(trimmed[i + 1..].to_string()));
        }
        if start == 0 {
            return Ok(Some(trimmed.to_string()));
        }
        chunk *= 4;
    }
}

pub(super) fn read_anchor(dir: &Path) -> Result<Option<Anchor>> {
    match std::fs::read_to_string(dir.join("anchor.json")) {
        Ok(t) => Ok(Some(
            serde_json::from_str(&t).context("audit anchor is not valid")?,
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).context("read audit anchor"),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LockKind {
    Exclusive,
    Shared,
}

/// Whether `f` is still the file at `path`. A prune or wipe replaces the file, and a handle
/// opened before that points at an unlinked inode whose writes nobody would ever read.
#[cfg(unix)]
fn is_current(f: &std::fs::File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (f.metadata(), std::fs::metadata(path)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

/// Elsewhere the file cannot be replaced while a handle is open, so the handle is current.
#[cfg(not(unix))]
fn is_current(_f: &std::fs::File, _path: &Path) -> bool {
    true
}

/// Open the log and take the lock, retrying while the file is replaced under us.
/// Exclusive creates the file; Shared returns `None` when there is none.
pub(super) fn lock_log(path: &Path, kind: LockKind) -> Result<Option<std::fs::File>> {
    for _ in 0..1000 {
        let f = match kind {
            LockKind::Exclusive => open_private(path, WriteMode::Append)?,
            LockKind::Shared => match std::fs::File::open(path) {
                Ok(f) => f,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e).with_context(|| format!("open {}", path.display())),
            },
        };
        match kind {
            LockKind::Exclusive => f.lock(),
            LockKind::Shared => f.lock_shared(),
        }
        .context("lock audit log")?;
        if is_current(&f, path) {
            return Ok(Some(f));
        }
        let _ = f.unlock();
    }
    anyhow::bail!("the audit log keeps being replaced")
}

fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Write `<dir>/<name>` through a 0600 temp file in `dir`: fsync, rename, fsync the directory.
fn write_atomic(dir: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    static TMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = TMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = dir.join(format!(".{name}.tmp-{}-{seq}", std::process::id()));
    let res = (|| -> Result<()> {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        let mut f = o
            .open(&tmp)
            .with_context(|| format!("create {}", tmp.display()))?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, dir.join(name)).with_context(|| format!("replace {name}"))?;
        sync_dir(dir);
        Ok(())
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

fn parse_lines(text: &str) -> Result<Vec<LogLine>> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .enumerate()
        .map(|(i, l)| {
            Ok(LogLine {
                text: l.to_string(),
                entry: serde_json::from_str(l)
                    .with_context(|| format!("audit line {} is not valid", i + 1))?,
            })
        })
        .collect()
}

/// The log and its anchor as one consistent snapshot, read under a shared lock.
pub(super) fn snapshot(config: &AppConfig) -> Result<(Vec<LogLine>, Option<Anchor>)> {
    let dir = audit_dir(config);
    let Some(mut f) = lock_log(&events_path(config), LockKind::Shared)? else {
        return Ok((Vec::new(), read_anchor(&dir)?));
    };
    let mut text = String::new();
    let read = f.read_to_string(&mut text).context("read audit log");
    // Anchor second: a prune writes it before the log, so it is never older than the text.
    let anchor = read_anchor(&dir);
    let _ = f.unlock();
    read?;
    Ok((parse_lines(&text)?, anchor?))
}

/// Every line of the log, stubs included, from a consistent snapshot.
pub(in crate::services::ai) fn read_lines(config: &AppConfig) -> Result<Vec<LogLine>> {
    Ok(snapshot(config)?.0)
}

/// Counts of one [`LockedLog::rewrite`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::services::ai) struct Rewritten {
    /// Entries turned into stubs by this call.
    pub stubbed: u64,
    /// Leading stubs folded into the anchor.
    pub dropped: u64,
}

/// The log held under the exclusive append lock. Everything that rewrites the file goes
/// through here; the lock is released on drop.
pub(in crate::services::ai) struct LockedLog {
    file: std::fs::File,
    dir: PathBuf,
}

impl LockedLog {
    /// Wait for the lock (appenders hold it for one line).
    pub(in crate::services::ai) fn lock(config: &AppConfig) -> Result<Self> {
        let dir = audit_dir(config);
        ensure_dir(dir.parent().unwrap_or(&dir))?;
        ensure_dir(&dir)?;
        let file = lock_log(&events_path(config), LockKind::Exclusive)?
            .context("audit log vanished while locking")?;
        Ok(Self { file, dir })
    }

    pub(in crate::services::ai) fn lines(&mut self) -> Result<Vec<LogLine>> {
        self.file.seek(SeekFrom::Start(0))?;
        let mut text = String::new();
        self.file
            .read_to_string(&mut text)
            .context("read audit log")?;
        parse_lines(&text)
    }

    /// Turn the entries in `stub_seqs` into stubs and fold the leading stubs into the anchor.
    /// The anchor is written first, then the log: if the process dies in between, the log
    /// still starts before the anchor and `verify` skips what the anchor already covers.
    pub(in crate::services::ai) fn rewrite(
        &mut self,
        stub_seqs: &HashSet<u64>,
    ) -> Result<Rewritten> {
        let lines = self.lines()?;
        let mut out = String::new();
        let mut done = Rewritten::default();
        let mut leading = true;
        let mut last_dropped: Option<&RawEntry> = None;
        for l in &lines {
            let e = &l.entry;
            let stub = e.pruned || stub_seqs.contains(&e.seq);
            if leading && stub {
                done.dropped += 1;
                if !e.pruned {
                    done.stubbed += 1;
                }
                last_dropped = Some(e);
                continue;
            }
            leading = false;
            if stub && !e.pruned {
                done.stubbed += 1;
                let s = RawEntry {
                    event: serde_json::Value::Null,
                    pruned: true,
                    ..e.clone()
                };
                out.push_str(&serde_json::to_string(&s)?);
            } else {
                out.push_str(&l.text);
            }
            out.push('\n');
        }
        if done.stubbed == 0 {
            return Ok(done);
        }
        if let Some(last) = last_dropped {
            let key = load_key(&self.dir)?;
            let sig = hex(&key
                .sign(anchor_message(last.seq, &last.hash).as_bytes())
                .to_bytes());
            let anchor = Anchor {
                seq: last.seq,
                hash: last.hash.clone(),
                pruned_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                sig,
            };
            write_atomic(
                &self.dir,
                "anchor.json",
                serde_json::to_string_pretty(&anchor)?.as_bytes(),
            )?;
        }
        write_atomic(&self.dir, "events.jsonl", out.as_bytes())?;
        Ok(done)
    }

    /// Remove the log and the anchor; the next append starts from genesis. The key stays.
    /// The anchor goes first. While `events.jsonl` still exists, writers wait on its lock;
    /// once it is gone a new writer starts a fresh file, and it must not find an old anchor
    /// to continue from. A crash in between leaves a log that fails `verify` until the
    /// wipe is run again.
    pub(in crate::services::ai) fn wipe(&mut self) -> Result<()> {
        for name in ["anchor.json", "events.jsonl"] {
            match std::fs::remove_file(self.dir.join(name)) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).with_context(|| format!("remove {name}")),
            }
        }
        sync_dir(&self.dir);
        Ok(())
    }
}

/// Fast-path line shape for streaming `read_entries` directly into `AiEvent`
/// without allocating a `serde_json::Value` tree or cloning.
#[derive(Deserialize)]
struct TypedAuditLine {
    seq: u64,
    ts: String,
    event: AiEvent,
    hash: String,
    #[serde(default)]
    pruned: bool,
}

/// Fallback line shape used only for pruned stubs (`event: null`) or unknown
/// future `AiEvent` variants, while still rejecting malformed JSON lines.
#[derive(Deserialize)]
struct FallbackAuditLine {
    seq: u64,
    #[serde(default)]
    pruned: bool,
    #[serde(rename = "ts")]
    _ts: serde::de::IgnoredAny,
    #[serde(rename = "event")]
    _event: serde::de::IgnoredAny,
    #[serde(rename = "prev_hash")]
    _prev_hash: serde::de::IgnoredAny,
    #[serde(rename = "hash")]
    _hash: serde::de::IgnoredAny,
    #[serde(rename = "sig")]
    _sig: serde::de::IgnoredAny,
}

/// All entries in order. Stubs are skipped silently; lines whose event can't be decoded are
/// skipped with a warning.
pub fn read_entries(config: &AppConfig) -> Result<Vec<AuditEntry>> {
    let Some(f) = lock_log(&events_path(config), LockKind::Shared)? else {
        return Ok(Vec::new());
    };
    let mut reader = BufReader::new(f);
    let res = (|| -> Result<Vec<AuditEntry>> {
        let mut out = Vec::new();
        let mut line_idx = 0usize;
        for line in (&mut reader).lines() {
            let line = line.context("read audit log")?;
            if line.trim().is_empty() {
                continue;
            }
            line_idx += 1;
            match serde_json::from_str::<TypedAuditLine>(&line) {
                Ok(parsed) => {
                    if !parsed.pruned {
                        out.push(AuditEntry {
                            seq: parsed.seq,
                            ts: parsed.ts,
                            event: parsed.event,
                            hash: parsed.hash,
                        });
                    }
                }
                Err(event_err) => {
                    let fallback: FallbackAuditLine = serde_json::from_str(&line)
                        .with_context(|| format!("audit line {line_idx} is not valid"))?;
                    if !fallback.pruned {
                        tracing::warn!(
                            "audit entry {} has an unknown event: {event_err}",
                            fallback.seq
                        );
                    }
                }
            }
        }
        Ok(out)
    })();
    let _ = reader.into_inner().unlock();
    res
}
