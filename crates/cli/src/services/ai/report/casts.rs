//! Asciicast recordings of agent output, kept next to the audit log.

use crate::config::AppConfig;
use crate::services::ai::types::ExecResult;
use crate::services::recording::{Recorder, recordings_dir};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Minimum time between automatic `recordings/` prune scans per directory.
const PRUNE_INTERVAL: Duration = Duration::from_secs(60);

/// Cap tracked directories so temporary test paths do not accumulate indefinitely.
const MAX_TRACKED_DIRS: usize = 64;

static LAST_PRUNE: OnceLock<Mutex<HashMap<PathBuf, Instant>>> = OnceLock::new();

fn last_prune_map() -> &'static Mutex<HashMap<PathBuf, Instant>> {
    LAST_PRUNE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The file-name form of a run or call id.
pub fn safe_part(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn cast_name(run_id: &str, call_id: &str) -> String {
    format!("ai-{}-{}.cast", safe_part(run_id), safe_part(call_id))
}

/// Path of the recording of one call.
pub fn cast_path(config: &AppConfig, run_id: &str, call_id: &str) -> PathBuf {
    recordings_dir(config).join(cast_name(run_id, call_id))
}

/// Recordings of a run (full run id), sorted by name.
pub fn run_casts(config: &AppConfig, run_id: &str) -> Vec<PathBuf> {
    let prefix = format!("ai-{}-", safe_part(run_id));
    let mut v: Vec<PathBuf> = std::fs::read_dir(recordings_dir(config))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with(&prefix) && n.ends_with(".cast"))
                .unwrap_or(false)
        })
        .collect();
    v.sort();
    v
}

/// Drop `ai-*.cast` files older than `recording.retention_days` (0 = keep forever).
fn prune_ai_casts(config: &AppConfig) {
    let days = config.recording.retention_days;
    if days == 0 {
        return;
    }
    let Some(cutoff) = std::time::SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(u64::from(days) * 86_400))
    else {
        return;
    };
    for e in std::fs::read_dir(recordings_dir(config))
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with("ai-") && name.ends_with(".cast")) {
            continue;
        }
        if let Ok(m) = e.metadata().and_then(|m| m.modified())
            && m < cutoff
        {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Throttled wrapper around [`prune_ai_casts`] used by [`record_output`].
///
/// Runs immediately on the first call for a given recordings directory, then at
/// most once per `interval`. Returns `true` when a prune scan ran.
fn maybe_prune_ai_casts_at(config: &AppConfig, interval: Duration, now: Instant) -> bool {
    if config.recording.retention_days == 0 {
        return false;
    }
    let dir = recordings_dir(config);
    {
        let mut map = last_prune_map().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(last) = map.get(&dir)
            && now.saturating_duration_since(*last) < interval
        {
            return false;
        }
        if map.len() >= MAX_TRACKED_DIRS && !map.contains_key(&dir) {
            map.retain(|_, ts| now.saturating_duration_since(*ts) < interval);
            if map.len() >= MAX_TRACKED_DIRS
                && let Some(oldest) = map.iter().min_by_key(|(_, ts)| *ts).map(|(p, _)| p.clone())
            {
                map.remove(&oldest);
            }
        }
        map.insert(dir, now);
    }
    prune_ai_casts(config);
    true
}

fn maybe_prune_ai_casts(config: &AppConfig) {
    let _ = maybe_prune_ai_casts_at(config, PRUNE_INTERVAL, Instant::now());
}

/// Store the output of one call as an asciicast recording when `ai.record_output` is on.
pub fn record_output(
    config: &AppConfig,
    run_id: &str,
    call_id: &str,
    command: &str,
    result: &ExecResult,
) -> anyhow::Result<()> {
    if !config.ai.record_output {
        return Ok(());
    }
    maybe_prune_ai_casts(config);
    let path = cast_path(config, run_id, call_id);
    let title = format!("ai {run_id} {call_id}: {command}");
    let mut rec = Recorder::create(
        &path,
        80,
        24,
        &title,
        config.recording.max_bytes_per_session.max(64 * 1024),
    )?;
    let crlf = |s: &str| s.replace("\r\n", "\n").replace('\n', "\r\n");
    rec.output(&format!("$ {}\r\n", crlf(command)));
    for stream in [&result.stdout, &result.stderr] {
        if !stream.is_empty() {
            rec.output(&crlf(stream));
            if !stream.ends_with('\n') {
                rec.output("\r\n");
            }
        }
    }
    let status = if result.timed_out {
        "[timed out]".to_string()
    } else if let Some(c) = result.exit_code {
        format!("[exit {c}]")
    } else {
        "[no exit code]".to_string()
    };
    let trunc = if result.truncated {
        " [output truncated]"
    } else {
        ""
    };
    rec.output(&format!("{status}{trunc}\r\n"));
    rec.finish();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_in(dir: &std::path::Path, retention_days: u32) -> AppConfig {
        let mut cfg = AppConfig {
            database_path: dir.join("bssh.db"),
            ..AppConfig::default()
        };
        cfg.recording.retention_days = retention_days;
        cfg
    }

    #[test]
    fn maybe_prune_throttles_per_directory_and_runs_after_interval() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = config_in(tmp.path(), 7);
        let dir = recordings_dir(&cfg);
        std::fs::create_dir_all(&dir).unwrap();

        let t0 = Instant::now();
        // First call for this directory prunes immediately.
        assert!(maybe_prune_ai_casts_at(&cfg, PRUNE_INTERVAL, t0));
        // Immediate follow-up within the interval is throttled.
        assert!(!maybe_prune_ai_casts_at(
            &cfg,
            PRUNE_INTERVAL,
            t0 + Duration::from_secs(10),
        ));
        assert!(!maybe_prune_ai_casts_at(
            &cfg,
            PRUNE_INTERVAL,
            t0 + Duration::from_secs(59),
        ));
        // Once the interval elapses, pruning runs again.
        assert!(maybe_prune_ai_casts_at(
            &cfg,
            PRUNE_INTERVAL,
            t0 + PRUNE_INTERVAL,
        ));
        // And is throttled again right after.
        assert!(!maybe_prune_ai_casts_at(
            &cfg,
            PRUNE_INTERVAL,
            t0 + PRUNE_INTERVAL + Duration::from_secs(1),
        ));

        // A different directory has its own independent throttle slot.
        let tmp2 = tempfile::tempdir().unwrap();
        let cfg2 = config_in(tmp2.path(), 7);
        assert!(maybe_prune_ai_casts_at(&cfg2, PRUNE_INTERVAL, t0));
    }

    #[test]
    fn retention_zero_short_circuits_without_scanning() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = config_in(tmp.path(), 0);
        assert!(!maybe_prune_ai_casts_at(
            &cfg,
            PRUNE_INTERVAL,
            Instant::now(),
        ));
    }
}
