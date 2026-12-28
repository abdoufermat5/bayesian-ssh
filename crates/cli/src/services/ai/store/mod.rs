//! Runs, approvals and grants in SQLite (`<ai_dir>/runs.db`).
//!
//! Several processes share this file (one `bssh ai mcp` per agent, plus the CLI and the
//! desktop app), so the database runs in WAL mode with a busy timeout. The file is 0600 and
//! its directory 0700.
//!
//! Used by the policy engine, the MCP server (runs, changes), the audit and reports, and
//! the desktop app (grants, history).

use super::types::{ApprovalOutcome, ApprovalRequest, Grant, ToolName};
use crate::config::{AppConfig, enforce_secure_dir, enforce_secure_file};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

/// Kinds of per-run counters (calls per minute, denials per minute...).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CounterKind {
    /// Every tool call that reached the policy engine.
    Call,
    /// Every call the engine denied.
    Denial,
    /// A call aimed at a host outside the policy scope (probing).
    Probe,
}

impl CounterKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Call => "call",
            Self::Denial => "denial",
            Self::Probe => "probe",
        }
    }
}

/// One row of `runs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRecord {
    pub id: String,
    pub client: String,
    pub on_behalf_of: String,
    pub policy: String,
    /// RFC 3339.
    pub started: String,
    pub ended: Option<String>,
    pub reason: Option<String>,
}

/// Counters older than this are dropped on write.
const COUNTER_RETENTION_SECS: i64 = 3600;

/// SQLite store for runs, approval requests, grants and budget counters.
pub struct AiStore {
    conn: Mutex<Connection>,
    path: PathBuf,
}

impl AiStore {
    /// Open (and create) `<ai_dir>/runs.db` for this environment.
    pub fn open(config: &AppConfig) -> Result<Self> {
        Self::open_in(&super::ai_dir(config))
    }

    /// Open (and create) `<dir>/runs.db`. Used by tests with a temp dir.
    pub fn open_in(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        enforce_secure_dir(dir);
        let path = dir.join("runs.db");
        let conn = Connection::open(&path).with_context(|| format!("open {}", path.display()))?;
        conn.busy_timeout(Duration::from_secs(15))?;
        // Switching to WAL and creating tables need a lock that the busy timeout does not
        // always cover when several processes open a fresh database at once: retry.
        let mut attempt = 0;
        loop {
            // `journal_mode` returns a row, so it can't go through execute_batch.
            let init = conn
                .query_row("PRAGMA journal_mode=WAL", [], |r| r.get::<_, String>(0))
                .map(|_| ())
                // NORMAL is safe in WAL mode and avoids an fsync per write.
                .and_then(|_| conn.execute_batch("PRAGMA synchronous=NORMAL"))
                .and_then(|_| conn.execute_batch(SCHEMA));
            match init {
                Ok(()) => break,
                Err(e) if attempt < 100 && is_busy(&e) => {
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(e) => return Err(e.into()),
            }
        }
        enforce_secure_file(&path);
        Ok(Self {
            conn: Mutex::new(conn),
            path,
        })
    }

    /// Open an ephemeral in-memory SQLite store (used for pure policy previews & tests).
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory().context("open in-memory AI store")?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self {
            conn: Mutex::new(conn),
            path: PathBuf::from(":memory:"),
        })
    }

    /// Where the database lives.
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn db(&self) -> Result<MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| anyhow::anyhow!("AI store lock poisoned"))
    }
}

fn is_busy(e: &rusqlite::Error) -> bool {
    matches!(
        e,
        rusqlite::Error::SqliteFailure(f, _)
            if matches!(f.code, rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
    )
}

fn row_to_run(r: &rusqlite::Row<'_>) -> rusqlite::Result<RunRecord> {
    Ok(RunRecord {
        id: r.get(0)?,
        client: r.get(1)?,
        on_behalf_of: r.get(2)?,
        policy: r.get(3)?,
        started: r.get(4)?,
        ended: r.get(5)?,
        reason: r.get(6)?,
    })
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS runs (
    id TEXT PRIMARY KEY,
    client TEXT NOT NULL,
    on_behalf_of TEXT NOT NULL,
    policy TEXT NOT NULL,
    started TEXT NOT NULL,
    ended TEXT,
    reason TEXT
);
CREATE TABLE IF NOT EXISTS approvals (
    request_id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL,
    client TEXT NOT NULL,
    tier TEXT NOT NULL,
    subject TEXT NOT NULL,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    status TEXT NOT NULL,
    outcome TEXT,
    decided_at TEXT,
    decided_by TEXT
);
CREATE INDEX IF NOT EXISTS idx_approvals_run ON approvals (run_id, status);
CREATE TABLE IF NOT EXISTS grants (
    grant_id TEXT PRIMARY KEY,
    run_id TEXT,
    tool TEXT NOT NULL,
    hosts TEXT NOT NULL,
    target TEXT,
    expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    revoked INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS counters (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_counters ON counters (run_id, kind, at);
CREATE TABLE IF NOT EXISTS changes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id TEXT NOT NULL,
    label TEXT NOT NULL,
    at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_changes ON changes (run_id);
";

mod grants;
mod runs;

#[cfg(test)]
mod tests;
