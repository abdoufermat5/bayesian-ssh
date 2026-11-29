//! Idle-connection pool for the active environment's SQLite database.
//!
//! Reusing a connection keeps SQLite's page cache and prepared statements warm
//! across IPC calls. Two rules keep that safe when the file is replaced while the
//! app runs (`bssh restore` renames a new file over the database):
//!
//! - a pooled connection is reused only while the path still names the file it
//!   was opened on, so nothing keeps reading or writing the old, unlinked file;
//! - idle connections are closed after [`IDLE_TTL`]. The last close of a WAL
//!   database checkpoints and deletes its `-wal`/`-shm` files, so a restore almost
//!   never finds them left behind for the restored file to replay.

use super::{CommandError, load_config};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::Database;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Idle connections kept at most.
const MAX_IDLE: usize = 4;
/// An idle connection is closed after this long. IPC bursts (startup, a view
/// switch) reuse connections; a quiet app holds none open.
const IDLE_TTL: Duration = Duration::from_secs(5);

/// Which file a path names: a rename over it changes the identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileId {
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(not(unix))]
    created: Option<std::time::SystemTime>,
}

fn file_id(path: &Path) -> Option<FileId> {
    let meta = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(FileId {
            dev: meta.dev(),
            ino: meta.ino(),
        })
    }
    #[cfg(not(unix))]
    {
        Some(FileId {
            created: meta.created().ok(),
        })
    }
}

struct Idle {
    path: PathBuf,
    window_days: u32,
    file: Option<FileId>,
    db: Database,
    since: Instant,
}

#[derive(Default)]
struct Pool {
    idle: Vec<Idle>,
}

impl Pool {
    /// An idle connection for `path` opened on the file `current` names. Entries
    /// for `path` opened on another file are removed and returned for closing.
    fn take(
        &mut self,
        path: &Path,
        window_days: u32,
        current: Option<FileId>,
    ) -> (Option<Idle>, Vec<Idle>) {
        let (stale, keep): (Vec<Idle>, Vec<Idle>) = std::mem::take(&mut self.idle)
            .into_iter()
            .partition(|e| e.path == path && (current.is_none() || e.file != current));
        self.idle = keep;
        let hit = self
            .idle
            .iter()
            .rposition(|e| e.path == path && e.window_days == window_days)
            .map(|idx| self.idle.swap_remove(idx));
        (hit, stale)
    }

    /// Park `entry`; returns the oldest entry when over [`MAX_IDLE`].
    fn put(&mut self, entry: Idle) -> Option<Idle> {
        self.idle.push(entry);
        (self.idle.len() > MAX_IDLE).then(|| self.idle.remove(0))
    }

    /// Remove (for closing) every entry idle for longer than `ttl`.
    fn expire(&mut self, now: Instant, ttl: Duration) -> Vec<Idle> {
        let (expired, keep) = std::mem::take(&mut self.idle)
            .into_iter()
            .partition(|e| now.saturating_duration_since(e.since) >= ttl);
        self.idle = keep;
        expired
    }
}

static POOL: Mutex<Pool> = Mutex::new(Pool { idle: Vec::new() });
static REAPER_RUNNING: AtomicBool = AtomicBool::new(false);

fn pool() -> MutexGuard<'static, Pool> {
    POOL.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Close idle connections past [`IDLE_TTL`] in the background; the thread exits
/// once the pool is empty and the next return starts a new one.
fn ensure_reaper() {
    if REAPER_RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("db-pool-reaper".into())
        .spawn(|| {
            loop {
                std::thread::sleep(IDLE_TTL / 2);
                let (expired, empty) = {
                    let mut pool = pool();
                    let expired = pool.expire(Instant::now(), IDLE_TTL);
                    let empty = pool.idle.is_empty();
                    // Under the lock: a return after this sees `false` and respawns.
                    if empty {
                        REAPER_RUNNING.store(false, Ordering::Release);
                    }
                    (expired, empty)
                };
                // Close outside the lock: the last close of a file checkpoints it.
                drop(expired);
                if empty {
                    break;
                }
            }
        });
    if spawned.is_err() {
        REAPER_RUNNING.store(false, Ordering::Release);
    }
}

/// RAII handle to a pooled SQLite [`Database`] connection.
///
/// Derefs to [`Database`] and returns the connection to the idle pool on drop.
pub struct PooledDatabase {
    path: PathBuf,
    window_days: u32,
    file: Option<FileId>,
    db: Option<Database>,
}

impl std::ops::Deref for PooledDatabase {
    type Target = Database;

    fn deref(&self) -> &Self::Target {
        self.db
            .as_ref()
            .expect("PooledDatabase holds Database until Drop")
    }
}

impl Drop for PooledDatabase {
    fn drop(&mut self) {
        let Some(db) = self.db.take() else {
            return;
        };
        if std::thread::panicking() {
            return;
        }
        let evicted = pool().put(Idle {
            path: std::mem::take(&mut self.path),
            window_days: self.window_days,
            file: self.file,
            db,
            since: Instant::now(),
        });
        drop(evicted);
        ensure_reaper();
    }
}

pub fn open_db_and_config() -> Result<(PooledDatabase, AppConfig), CommandError> {
    let config = load_config()?;
    Ok((open_pooled_db(&config)?, config))
}

/// Idle pooled connection for `config`'s database, or a freshly opened one.
pub fn open_pooled_db(config: &AppConfig) -> Result<PooledDatabase, CommandError> {
    let path = config.database_path.clone();
    let window_days = config.prediction.window_days;
    let current = file_id(&path);
    let (hit, stale) = pool().take(&path, window_days, current);
    // Connections to a replaced file are closed, never reused, and closed before
    // the fresh open below: the old file's last close checkpoints and unlinks the
    // `-wal` path both files share, so the new connection cannot replay it.
    drop(stale);
    if let Some(entry) = hit {
        return Ok(PooledDatabase {
            path,
            window_days,
            file: entry.file,
            db: Some(entry.db),
        });
    }
    let db = Database::new(config)?;
    // Taken before the open when the file existed, so a rename racing the open
    // makes the next checkout see a mismatch rather than trust the wrong file.
    let file = current.or_else(|| file_id(&path));
    Ok(PooledDatabase {
        path,
        window_days,
        file,
        db: Some(db),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use bayesian_ssh::models::Connection;

    fn config_at(path: &Path) -> AppConfig {
        AppConfig {
            database_path: path.to_path_buf(),
            ..AppConfig::default()
        }
    }

    fn idle(db: Database, path: &Path, file: Option<FileId>, since: Instant) -> Idle {
        Idle {
            path: path.to_path_buf(),
            window_days: 30,
            file,
            db,
            since,
        }
    }

    #[test]
    fn a_renamed_over_database_is_reopened_not_reused() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("history.db");
        let restored = dir.path().join("restored.db");
        let live_cfg = config_at(&live);

        // Warm the pool with a connection to the original file.
        drop(open_pooled_db(&live_cfg).unwrap());

        // Build the backup elsewhere, then replace the live file the way the
        // CLI's restore command does: rename over it, then drop the old sidecars.
        {
            let db = Database::new(&config_at(&restored)).unwrap();
            let conn = Connection::new("restored-host".into(), "h".into(), "ops".into(), 22);
            db.add_connection(&conn).unwrap();
        }
        std::fs::rename(&restored, &live).unwrap();
        for suffix in ["-journal", "-wal", "-shm"] {
            let mut sidecar = live.as_os_str().to_owned();
            sidecar.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(sidecar));
        }

        let db = open_pooled_db(&live_cfg).unwrap();
        let names: Vec<String> = db
            .list_connections(None, false)
            .unwrap()
            .into_iter()
            .map(|c| c.name)
            .collect();
        assert_eq!(names, ["restored-host"]);
        // The stale connection was closed, not parked again.
        drop(db);
        let pooled = pool().idle.iter().filter(|e| e.path == live).count();
        assert_eq!(pooled, 1);
    }

    #[test]
    fn take_evicts_entries_for_another_file_and_keeps_other_paths() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.db");
        let b = dir.path().join("b.db");
        let db_a = Database::new(&config_at(&a)).unwrap();
        let db_b = Database::new(&config_at(&b)).unwrap();
        let (id_a, id_b) = (file_id(&a), file_id(&b));
        let now = Instant::now();

        let mut pool = Pool::default();
        // A connection recorded against b's identity under a's path is stale.
        pool.idle.push(idle(db_a, &a, id_b, now));
        pool.idle.push(idle(db_b, &b, id_b, now));

        let (hit, stale) = pool.take(&a, 30, id_a);
        assert!(hit.is_none());
        assert_eq!(stale.len(), 1);
        assert_eq!(pool.idle.len(), 1, "b's connection stays pooled");

        let (hit, stale) = pool.take(&b, 30, id_b);
        assert!(hit.is_some() && stale.is_empty());
    }

    #[test]
    fn idle_entries_expire_and_the_pool_is_capped() {
        let dir = tempfile::tempdir().unwrap();
        let t0 = Instant::now();
        let mut pool = Pool::default();
        for i in 0..MAX_IDLE + 1 {
            let path = dir.path().join(format!("{i}.db"));
            let db = Database::new(&config_at(&path)).unwrap();
            let since = t0 + Duration::from_secs(i as u64);
            let evicted = pool.put(idle(db, &path, file_id(&path), since));
            assert_eq!(evicted.is_some(), i == MAX_IDLE, "only the overflow evicts");
        }
        assert_eq!(pool.idle.len(), MAX_IDLE);

        // Entries 1..=4 were parked at t0+1s..t0+4s; at t0+7s with a 5 s TTL,
        // those parked at 1s and 2s have expired.
        let expired = pool.expire(t0 + Duration::from_secs(7), IDLE_TTL);
        assert_eq!(expired.len(), 2);
        assert_eq!(pool.idle.len(), MAX_IDLE - 2);
    }
}
