//! Cleaning up AI data: log entries, recordings, change backups and runs-database rows.
//!
//! The audit log is a signed hash chain, so entries are never deleted outright: a pruned
//! entry becomes a stub and the leading stubs fold into `audit/anchor.json` (see
//! [`super::audit`]). Everything else is plain files and rows keyed by run id.
//!
//! Rules that hold for every mode:
//!
//! * a run that is active is never touched. A run is active when it has a live control
//!   socket, or when nothing says it ended (no `RunEnded` in the log, no end in the runs
//!   database) and it started less than 24 hours ago;
//! * the log is only rewritten under the exclusive lock appends use, and the plan is
//!   rebuilt under that lock, so a stale plan is never trusted;
//! * in archive mode the archive is complete and fsynced before anything is deleted.

use super::audit::{self, LockedLog, LogLine};
use super::feed::event_run_id;
use super::report::{run_casts, safe_part};
use super::store::AiStore;
use super::types::AiEvent;
use super::{ai_dir, control_client};
use crate::config::AppConfig;
use crate::services::recording::recordings_dir;
use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};

/// A run with no end that started longer ago than this, and no live socket, is abandoned.
const ABANDONED_AFTER_HOURS: i64 = 24;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PruneSelection {
    /// Runs that ended before now - days.
    OlderThan { days: u32 },
    /// These run ids (full or unique prefix, like `bssh ai log <run>`).
    Runs { ids: Vec<String> },
    /// Every ended run.
    All,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum PruneMode {
    /// Remove the data (log entries become stubs/anchor).
    #[default]
    Delete,
    /// Copy everything to an archive dir first, then remove.
    Archive,
    /// Selection must be All: reset the chain and remove every AI artifact.
    Wipe,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PruneWhat {
    /// Log entries (and the change records the reports are built from).
    pub audit: bool,
    /// `.cast` files.
    pub recordings: bool,
    /// Change backups (undo points are lost!).
    pub backups: bool,
    /// Runs/approvals/grants/counters rows.
    pub runs_db: bool,
}

impl Default for PruneWhat {
    fn default() -> Self {
        Self {
            audit: true,
            recordings: true,
            backups: true,
            runs_db: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PruneRequest {
    pub selection: PruneSelection,
    pub mode: PruneMode,
    #[serde(default)]
    pub what: PruneWhat,
    /// Archive destination; None = ai_dir/archive/<stamp>/.
    pub archive_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrunedRun {
    pub run_id: String,
    pub client: Option<String>,
    pub started: Option<String>,
    pub ended: Option<String>,
    pub entries: u64,
    pub recordings: u64,
    pub backup_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrunePlan {
    pub runs: Vec<PrunedRun>,
    /// Active runs that matched but are skipped.
    pub skipped_active: Vec<String>,
    pub entries: u64,
    pub recordings: u64,
    /// Total bytes freed (approx).
    pub bytes: u64,
    pub log_bytes_before: u64,
    pub mode: PruneMode,
    pub archive_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PruneOutcome {
    pub plan: PrunePlan,
    pub log_bytes_after: u64,
    pub archive_dir: Option<PathBuf>,
    /// `verify()` after the prune.
    pub verify_ok: bool,
}

/// Size of the AI data on disk, for the UI header.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AiStorage {
    pub log_bytes: u64,
    pub recordings_bytes: u64,
    pub backups_bytes: u64,
    pub runs_db_bytes: u64,
    pub archives_bytes: u64,
    pub runs: u64,
    pub oldest: Option<String>,
}

// ------------------------------------------------------------------ public API

/// Dry run: what [`execute`] would do. Reads only.
///
/// # Errors
/// Returns an error when the selection names no run (or an ambiguous one), when `Wipe` is
/// combined with a narrower selection, or when the log or the runs database cannot be read.
pub fn plan(config: &AppConfig, req: &PruneRequest) -> Result<PrunePlan> {
    let lines = audit::read_lines(config)?;
    Ok(prepare(config, req, &lines, Utc::now())?.plan)
}

/// Do it. Re-plans under the lock (never trusts a stale plan).
///
/// # Errors
/// Returns an error when the plan is invalid (see [`plan`]), when a wipe finds active runs,
/// or when the archive, the log rewrite or a deletion fails. A failure after the archive was
/// written leaves a complete archive and a partly pruned store; running again finishes it.
pub fn execute(config: &AppConfig, req: &PruneRequest) -> Result<PruneOutcome> {
    let mut log = LockedLog::lock(config)?;
    let lines = log.lines()?;
    let prep = prepare(config, req, &lines, Utc::now())?;
    let wipe = req.mode == PruneMode::Wipe;
    if wipe && !prep.plan.skipped_active.is_empty() {
        anyhow::bail!(
            "cannot wipe while {} run(s) are active: {}. Stop them, or prune only the ended runs",
            prep.plan.skipped_active.len(),
            prep.plan.skipped_active.join(", ")
        );
    }
    let mut archive_dir = None;
    if !prep.chosen.is_empty() || wipe {
        if req.mode == PruneMode::Archive {
            archive_dir = Some(write_archive(config, req, &prep, &lines)?);
        }
        if wipe {
            apply_wipe(config, &mut log)?;
        } else {
            apply_prune(config, &mut log, &prep)?;
        }
    }
    drop(log);
    let after = file_len(&audit::events_path(config)) + file_len(&audit::anchor_path(config));
    let verify_ok = audit::verify(config)?.ok;
    let mut plan = prep.plan;
    plan.archive_dir = archive_dir.clone();
    Ok(PruneOutcome {
        plan,
        log_bytes_after: after,
        archive_dir,
        verify_ok,
    })
}

/// Size of the AI data on disk.
///
/// # Errors
/// Returns an error when the log or the runs database cannot be read.
pub fn storage(config: &AppConfig) -> Result<AiStorage> {
    let ai = ai_dir(config);
    let lines = audit::read_lines(config)?;
    let runs = gather(config, &lines)?;
    let oldest = runs
        .iter()
        .filter_map(|r| Some((parse_ts(r.started.as_deref()?)?, r.started.clone()?)))
        .min_by_key(|(t, _)| *t)
        .map(|(_, s)| s);
    let db = ai.join("runs.db");
    let db_bytes: u64 = ["", "-wal", "-shm"]
        .iter()
        .map(|suffix| {
            let mut name = db.clone().into_os_string();
            name.push(suffix);
            file_len(Path::new(&name))
        })
        .sum();
    Ok(AiStorage {
        log_bytes: file_len(&audit::events_path(config)) + file_len(&audit::anchor_path(config)),
        recordings_bytes: all_casts(config).iter().map(|p| file_len(p)).sum(),
        backups_bytes: tree_size(&ai.join("backups")),
        runs_db_bytes: db_bytes,
        archives_bytes: tree_size(&ai.join("archive")),
        runs: runs.len() as u64,
        oldest,
    })
}

mod delete;
mod scan;

use delete::{apply_prune, apply_wipe, write_archive};
use scan::{
    Prepared, RunAcc, all_casts, default_archive_dir, file_len, gather, parse_ts, prepare,
    tree_size,
};

#[cfg(test)]
mod tests;
