use crate::config::AppConfig;
use anyhow::Result;
use rusqlite::Connection as SqliteConnection;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;

pub struct Database {
    pub(crate) conn: SqliteConnection,
    pub(crate) window_days: u32,
}

mod alias;
mod connection;
mod migrations;
#[cfg(test)]
mod perf_tests;
mod scheduler;
#[cfg(test)]
mod scheduler_tests;
mod search;
mod session;
mod snippet;
mod source;
mod tag;
#[cfg(test)]
mod tests;
mod tunnel;
mod workspace;

pub use connection::BatchInsertResult;
use migrations::SCHEMA_VERSION;
pub use scheduler::*;
pub(crate) use search::weekday_name;
pub use search::{Prediction, RankContext, ScoreBreakdown, SearchField};
pub use session::{ActiveSession, live_pid};
pub use source::SourceSummary;

/// How long a statement waits on a lock held by another process (the CLI
/// and the desktop app share the same database file) before failing with
/// `SQLITE_BUSY`.
const BUSY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Database paths whose directory, permissions, schema migrations and indexes
/// have already been set up by this process. Opening one of these again only
/// needs a fresh connection — the desktop app opens the database on every
/// command, and re-running the migration transaction (which takes the write
/// lock) each time is pure overhead.
static INITIALIZED_PATHS: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

impl Database {
    pub fn new(config: &AppConfig) -> Result<Self> {
        let path = &config.database_path;

        // Fast path: already initialized by this process. The file must still
        // exist (opening would recreate it empty) and carry the current schema
        // version (it may have been replaced, e.g. by `restore`, with an older
        // database that still needs migrating).
        let already_initialized = INITIALIZED_PATHS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(path);
        if already_initialized && path.exists() {
            let db = Self::open(config)?;
            if db.current_schema_version()? == SCHEMA_VERSION {
                return Ok(db);
            }
        }

        // Ensure database directory exists
        if let Some(parent) = path.parent() {
            crate::config::ensure_secure_dir(parent)?;
        }

        let db = Self::open(config)?;
        crate::config::enforce_secure_file(path);
        if db.current_schema_version()? != SCHEMA_VERSION {
            db.init()?;
        } else {
            let mode: String = db
                .conn
                .query_row("PRAGMA journal_mode", [], |r| r.get(0))
                .unwrap_or_default();
            if !mode.eq_ignore_ascii_case("wal") {
                let _ = db.conn.execute_batch("PRAGMA journal_mode = WAL;");
            }
        }

        INITIALIZED_PATHS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(path.clone());

        tracing::debug!("Database initialized at {:?}", path);
        Ok(db)
    }

    fn open(config: &AppConfig) -> Result<Self> {
        let conn = SqliteConnection::open(&config.database_path)?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -16000;
             PRAGMA mmap_size = 67108864;",
        )?;
        Ok(Database {
            conn,
            window_days: config.prediction.window_days,
        })
    }

    fn init(&self) -> Result<()> {
        self.conn.execute_batch("PRAGMA journal_mode = WAL;")?;
        // Use a single transaction for the full migration so the schema is
        // always either fully applied or fully rolled back. IMMEDIATE takes
        // the write lock up front so two processes opening the database
        // concurrently wait on `busy_timeout` instead of failing with
        // SQLITE_BUSY when upgrading a read lock mid-migration.
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let result: Result<()> = (|| {
            self.apply_migrations()?;
            self.create_indexes()?;
            Ok(())
        })();

        match result {
            Ok(()) => self.conn.execute_batch("COMMIT")?,
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                return Err(e);
            }
        }
        Ok(())
    }

    /// Helper for callers that need a single shared reference to the
    /// connection (e.g. for explicit transactions).
    pub fn raw_connection(&self) -> &SqliteConnection {
        &self.conn
    }

    /// Produce a consistent standalone copy of the database at `dest` using
    /// SQLite's `VACUUM INTO`. Unlike a raw file copy, this is safe while
    /// another process has the source open.
    pub fn vacuum_into(&self, dest: &std::path::Path) -> Result<()> {
        // VACUUM INTO accepts a bound expression, so the path is never
        // spliced into SQL text (and non-UTF-8 paths are rejected instead
        // of being lossily rewritten to a different file name).
        let dest = dest
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("backup path is not valid UTF-8: {}", dest.display()))?;
        self.conn
            .execute("VACUUM INTO ?1", rusqlite::params![dest])?;
        Ok(())
    }

    /// Load tag counts grouped by tag name in a single query (used by stats).
    pub fn tag_counts(&self) -> Result<HashMap<String, usize>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT tag, COUNT(*) FROM connection_tags GROUP BY tag")?;
        let rows = stmt.query_map([], |r| {
            let tag: String = r.get(0)?;
            let count: i64 = r.get(1)?;
            Ok((tag, count as usize))
        })?;
        let mut map = HashMap::new();
        for row in rows {
            let (tag, count) = row?;
            map.insert(tag, count);
        }
        Ok(map)
    }
}

/// Escape SQL LIKE wildcards (`%`, `_`, `\`) in a user-supplied string.
/// Pair with `ESCAPE '\'` in the SQL query.
pub(crate) fn escape_like(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(c);
            }
            other => out.push(other),
        }
    }
    out
}
