//! Live asciicast v2 session recorder for `bssh-gui-core`.
//!
//! Writes valid asciicast v2 `.cast` files with restrictive `0600` permissions
//! on Unix so recorded sessions can be loaded directly by
//! [`crate::replay_player::ReplayPlayer`].

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, ErrorKind, Write};
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use chrono::Utc;
use serde::Serialize;
use uuid::Uuid;

const FLUSH_INTERVAL: Duration = Duration::from_millis(1_000);
const FLUSH_BYTE_THRESHOLD: usize = 64 * 1024;

#[derive(Serialize)]
struct CastHeader<'a> {
    version: u8,
    width: u16,
    height: u16,
    timestamp: i64,
    title: &'a str,
}

struct ActiveCast {
    path: PathBuf,
    writer: BufWriter<File>,
    last_flush: Instant,
    unflushed_bytes: usize,
}

struct ActiveCastEntry {
    started_at: Instant,
    cast: Mutex<ActiveCast>,
}

/// Thread-safe manager for live asciicast v2 terminal session recordings.
#[derive(Clone, Default)]
pub struct LiveSessionRecorder {
    active: Arc<RwLock<HashMap<Uuid, Arc<ActiveCastEntry>>>>,
}

impl LiveSessionRecorder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts recording `session_id` to `<recordings_dir>/<timestamp>_<sanitized_host>.cast`
    /// with `0600` permissions on Unix and writes the asciicast v2 JSON header.
    pub fn start(
        &self,
        session_id: Uuid,
        host_label: &str,
        cols: u16,
        rows: u16,
        recordings_dir: &Path,
    ) -> Result<PathBuf> {
        fs::create_dir_all(recordings_dir).with_context(|| {
            format!(
                "failed to create recordings directory {}",
                recordings_dir.display()
            )
        })?;

        let timestamp = Utc::now().timestamp();
        let safe_host = sanitize_host_label(host_label);
        let (path, file) =
            create_recording_file(recordings_dir, timestamp, &safe_host, session_id)?;

        let mut writer = BufWriter::new(file);
        let header = CastHeader {
            version: 2,
            width: cols.max(1),
            height: rows.max(1),
            timestamp,
            title: host_label,
        };
        let header_line =
            serde_json::to_string(&header).context("failed to serialize asciicast v2 header")?;
        writeln!(writer, "{header_line}")
            .with_context(|| format!("failed to write header to {}", path.display()))?;
        writer
            .flush()
            .with_context(|| format!("failed to flush header to {}", path.display()))?;

        let now = Instant::now();
        let entry = Arc::new(ActiveCastEntry {
            started_at: now,
            cast: Mutex::new(ActiveCast {
                path: path.clone(),
                writer,
                last_flush: now,
                unflushed_bytes: 0,
            }),
        });

        let previous = {
            let mut guard = self.active.write().unwrap_or_else(|p| p.into_inner());
            guard.insert(session_id, entry)
        };
        if let Some(old) = previous {
            let mut old_cast = old.cast.lock().unwrap_or_else(|p| p.into_inner());
            let _ = old_cast.writer.flush();
        }

        Ok(path)
    }

    /// Appends a single timed `"o"` output frame to an active recording using buffered I/O.
    ///
    /// Serializes outside the global map lock and flushes when `>= 1000ms` has elapsed,
    /// `>= 64 KiB` of buffered frames have accumulated, or [`Self::stop`] is called.
    pub fn record_output(&self, session_id: Uuid, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let entry = {
            let guard = self.active.read().unwrap_or_else(|p| p.into_inner());
            guard.get(&session_id).cloned()
        };
        let Some(entry) = entry else {
            return;
        };

        let elapsed =
            (entry.started_at.elapsed().as_secs_f64() * 1_000_000.0).round() / 1_000_000.0;
        let payload = String::from_utf8_lossy(bytes);
        let line = match serde_json::to_string(&(elapsed, "o", payload.as_ref())) {
            Ok(line) => line,
            Err(err) => {
                tracing::warn!(
                    session_id = %session_id,
                    error = %err,
                    "failed to encode asciicast output frame"
                );
                return;
            }
        };

        let mut cast = entry.cast.lock().unwrap_or_else(|p| p.into_inner());
        if let Err(err) = writeln!(cast.writer, "{line}") {
            tracing::warn!(
                session_id = %session_id,
                error = %err,
                "failed to write asciicast output frame"
            );
            return;
        }
        cast.unflushed_bytes = cast.unflushed_bytes.saturating_add(line.len() + 1);
        if cast.unflushed_bytes >= FLUSH_BYTE_THRESHOLD
            || cast.last_flush.elapsed() >= FLUSH_INTERVAL
        {
            if let Err(err) = cast.writer.flush() {
                tracing::warn!(
                    session_id = %session_id,
                    error = %err,
                    "failed to flush asciicast output buffer"
                );
            } else {
                cast.unflushed_bytes = 0;
                cast.last_flush = Instant::now();
            }
        }
    }

    /// Stops recording `session_id`, flushes buffered output, and returns the `.cast` path.
    pub fn stop(&self, session_id: Uuid) -> Option<PathBuf> {
        let entry = self
            .active
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&session_id)?;
        let mut cast = entry.cast.lock().unwrap_or_else(|p| p.into_inner());
        let _ = cast.writer.flush();
        Some(cast.path.clone())
    }

    pub fn is_recording(&self, session_id: Uuid) -> bool {
        self.active
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .contains_key(&session_id)
    }

    pub fn active_count(&self) -> usize {
        self.active.read().unwrap_or_else(|p| p.into_inner()).len()
    }
}

fn create_recording_file(
    recordings_dir: &Path,
    timestamp: i64,
    safe_host: &str,
    session_id: Uuid,
) -> Result<(PathBuf, File)> {
    let primary = recordings_dir.join(format!("{timestamp}_{safe_host}.cast"));
    match open_new_cast_file(&primary) {
        Ok(file) => Ok((primary, file)),
        Err(err) if err.kind() == ErrorKind::AlreadyExists => {
            let short_id = session_id.simple().to_string();
            let fallback =
                recordings_dir.join(format!("{timestamp}_{safe_host}_{}.cast", &short_id[..8]));
            let file = open_new_cast_file(&fallback).with_context(|| {
                format!("failed to create recording file {}", fallback.display())
            })?;
            Ok((fallback, file))
        }
        Err(err) => Err(err)
            .with_context(|| format!("failed to create recording file {}", primary.display())),
    }
}

fn open_new_cast_file(path: &Path) -> std::io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    opts.mode(0o600);
    let file = opts.open(path)?;
    #[cfg(unix)]
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(file)
}

fn sanitize_host_label(label: &str) -> String {
    let mut out = String::with_capacity(label.len().min(64));
    let mut prev_sep = false;
    for ch in label.chars() {
        if out.len() >= 64 {
            break;
        }
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '.' {
            out.push(ch);
            prev_sep = false;
        } else if !prev_sep && !out.is_empty() {
            out.push('_');
            prev_sep = true;
        }
    }
    let trimmed = out.trim_matches(|c| c == '_' || c == '.');
    if trimmed.is_empty() {
        "session".to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay_player::ReplayPlayer;

    #[test]
    fn records_valid_asciicast_v2_loadable_by_replay_player() {
        let dir = tempfile::tempdir().expect("tempdir");
        let recorder = LiveSessionRecorder::new();
        let session_id = Uuid::new_v4();

        assert!(!recorder.is_recording(session_id));
        assert_eq!(recorder.active_count(), 0);

        let path = recorder
            .start(session_id, "ops@prod-web-01", 100, 30, dir.path())
            .expect("start recording");
        assert!(recorder.is_recording(session_id));
        assert_eq!(recorder.active_count(), 1);
        assert_eq!(path.extension().and_then(|e| e.to_str()), Some("cast"));

        #[cfg(unix)]
        {
            let mode = fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "expected 0600 permissions, got {mode:o}");
        }

        recorder.record_output(session_id, b"\x1b[32mhello\x1b[0m ");
        recorder.record_output(session_id, b"bayesian-ssh\r\n");
        recorder.record_output(session_id, b"");

        let stopped = recorder.stop(session_id).expect("stop returns path");
        assert_eq!(stopped, path);
        assert!(!recorder.is_recording(session_id));
        assert_eq!(recorder.active_count(), 0);
        assert!(recorder.stop(session_id).is_none());

        let mut player = ReplayPlayer::new();
        player
            .load_cast(&path)
            .expect("ReplayPlayer should load recorded cast");
        assert!(player.is_loaded());
        player.seek(1.0);
        let lines = player.plain_text_lines();
        assert!(
            lines.iter().any(|line| line.contains("hello bayesian-ssh")),
            "expected recorded output in replay screen, got: {lines:?}"
        );
    }

    #[test]
    fn sanitizes_host_labels_and_avoids_same_second_collisions() {
        assert_eq!(
            sanitize_host_label("user@host:22 / prod"),
            "user_host_22_prod"
        );
        assert_eq!(sanitize_host_label("../../../etc/passwd"), "etc_passwd");
        assert_eq!(sanitize_host_label("///"), "session");

        let dir = tempfile::tempdir().expect("tempdir");
        let recorder = LiveSessionRecorder::new();
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();

        let path_a = recorder
            .start(a, "prod-01", 80, 24, dir.path())
            .expect("start a");
        let path_b = recorder
            .start(b, "prod-01", 80, 24, dir.path())
            .expect("start b");
        assert_ne!(path_a, path_b);
        assert_eq!(recorder.active_count(), 2);

        recorder.stop(a);
        recorder.stop(b);
        assert_eq!(recorder.active_count(), 0);
    }
}
