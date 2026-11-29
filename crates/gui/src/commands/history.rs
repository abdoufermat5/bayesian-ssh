use super::{CommandError, open_db_and_config, run_blocking};
use bayesian_ssh::models::{ConnectionStats, SessionHistoryEntry, SessionTextHit};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Minimum seconds between `close_stale_sessions` write sweeps on history reads.
const STALE_SESSION_SWEEP_INTERVAL_SECS: u64 = 30;
static LAST_STALE_SWEEP_EPOCH_SECS: AtomicU64 = AtomicU64::new(0);

/// Force the next `get_history` call to sweep stale sessions (e.g. after
/// switching the active environment).
pub(crate) fn reset_stale_session_sweep() {
    LAST_STALE_SWEEP_EPOCH_SECS.store(0, Ordering::Relaxed);
}

fn should_sweep_stale_sessions(last: &AtomicU64, now_secs: u64) -> bool {
    loop {
        let prev = last.load(Ordering::Relaxed);
        if prev != 0 && now_secs.saturating_sub(prev) < STALE_SESSION_SWEEP_INTERVAL_SECS {
            return false;
        }
        let next = now_secs.max(1);
        if last
            .compare_exchange(prev, next, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
        {
            return true;
        }
    }
}

#[tauri::command]
pub async fn get_stats() -> Result<ConnectionStats, CommandError> {
    run_blocking(|| {
        let (db, _config) = open_db_and_config()?;
        db.stats().map_err(CommandError::from)
    })
    .await
}

#[tauri::command]
pub async fn get_history(limit: Option<usize>) -> Result<Vec<SessionHistoryEntry>, CommandError> {
    run_blocking(move || {
        let (db, config) = open_db_and_config()?;

        // Sessions whose process is gone (app quit/crash, killed terminal) would
        // otherwise stay "Running" forever. Throttle the write sweep so tab
        // switches don't acquire a SQLite write lock on every history read.
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(1);
        if should_sweep_stale_sessions(&LAST_STALE_SWEEP_EPOCH_SECS, now_secs) {
            db.close_stale_sessions()?;
        }

        let effective_limit = limit.unwrap_or(config.max_history_size.max(1));
        db.session_history(None, effective_limit, None, false)
            .map_err(CommandError::from)
    })
    .await
}

/// Maximum recording file size read into memory (50 MiB).
const MAX_RECORDING_BYTES: u64 = 50 * 1024 * 1024;

#[tauri::command]
pub async fn read_recording(session_id: String) -> Result<String, CommandError> {
    run_blocking(move || {
        let (db, config) = open_db_and_config()?;
        let (_, raw_path) = db
            .recording_path(&session_id)?
            .ok_or_else(|| format!("No recording found for session '{session_id}'"))?;

        let rec_dir = bayesian_ssh::services::recording::recordings_dir(&config);
        let canon_dir = std::fs::canonicalize(&rec_dir)
            .map_err(|e| CommandError::from(format!("Recordings directory unavailable: {e}")))?;
        let canon_file = std::fs::canonicalize(&raw_path)
            .map_err(|e| CommandError::from(format!("Recording file unavailable: {e}")))?;

        if !canon_file.starts_with(&canon_dir) {
            return Err("Refusing to read recording outside recordings directory".into());
        }

        let meta = std::fs::metadata(&canon_file)
            .map_err(|e| CommandError::from(format!("Failed to stat recording: {e}")))?;
        if meta.len() > MAX_RECORDING_BYTES {
            return Err(format!(
                "Recording exceeds the {} MiB size limit.",
                MAX_RECORDING_BYTES / (1024 * 1024)
            )
            .into());
        }

        use std::io::Read;
        let file = std::fs::File::open(&canon_file)
            .map_err(|e| CommandError::from(format!("Failed to read recording: {e}")))?;
        let mut buf = Vec::new();
        file.take(MAX_RECORDING_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|e| CommandError::from(format!("Failed to read recording: {e}")))?;
        if buf.len() as u64 > MAX_RECORDING_BYTES {
            return Err(format!(
                "Recording exceeds the {} MiB size limit.",
                MAX_RECORDING_BYTES / (1024 * 1024)
            )
            .into());
        }
        String::from_utf8(buf)
            .map_err(|e| CommandError::from(format!("Recording is not valid UTF-8: {e}")))
    })
    .await
}

#[tauri::command]
pub async fn search_session_text(
    query: String,
    limit: Option<usize>,
) -> Result<Vec<SessionTextHit>, CommandError> {
    run_blocking(move || {
        let (db, _config) = open_db_and_config()?;
        let effective_limit = limit.unwrap_or(50).clamp(1, 500);
        db.search_session_text(&query, None, None, effective_limit)
            .map_err(CommandError::from)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_session_sweep_is_throttled_within_interval() {
        let stamp = AtomicU64::new(0);
        assert!(should_sweep_stale_sessions(&stamp, 1_000));
        assert!(!should_sweep_stale_sessions(&stamp, 1_000));
        assert!(!should_sweep_stale_sessions(&stamp, 1_029));
        assert!(should_sweep_stale_sessions(&stamp, 1_030));
        assert!(!should_sweep_stale_sessions(&stamp, 1_059));
    }
}
