//! Live background scheduler runtime and snapshot builder for `bssh-gui-core`.
//!
//! Supervises periodic `tick_once` execution, manual/dry-run job triggers, and
//! test webhook calls on a dedicated worker thread with a current-thread Tokio
//! runtime so UI threads never block.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use anyhow::Result;
#[cfg(test)]
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::Database;
#[cfg(test)]
use bayesian_ssh::models::TriggerKind;
use bayesian_ssh::models::{RunStatus, ScheduleRun, ScheduledJob};
use bayesian_ssh::services::scheduler::cron;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::events::{CoreEvent, EventBus};

mod worker;

use worker::{SchedulerWorkerGuard, WorkerCommand, spawn_worker};

const RECENT_RUNS_LIMIT: usize = 50;
const NEXT_RUNS_PREVIEW_COUNT: usize = 5;

/// Enriched view of a scheduled job for GUI display.
#[derive(Debug, Clone)]
pub struct ScheduledJobView {
    pub job: ScheduledJob,
    pub human_schedule: String,
    pub next_runs: Vec<DateTime<Utc>>,
    pub last_run: Option<ScheduleRun>,
}

/// Immutable point-in-time snapshot of scheduler state for GPUI views.
#[derive(Debug, Clone, Default)]
pub struct SchedulerSnapshot {
    pub workspace: String,
    pub jobs: Vec<ScheduledJobView>,
    pub recent_runs: Vec<ScheduleRun>,
    pub runs_by_job: HashMap<Uuid, Vec<ScheduleRun>>,
    pub active_runner_ids: Vec<String>,
    pub running_count: usize,
    pub latest_failed: bool,
    pub last_tick_at: Option<DateTime<Utc>>,
    pub last_tick_error: Option<String>,
}

struct SharedState {
    workspace: String,
    snapshot: SchedulerSnapshot,
    revision: u64,
    polled_revision: u64,
}

/// Cloneable handle to the background scheduler loop and its latest snapshot.
///
/// The background worker stops cleanly once the last clone is dropped.
#[derive(Clone)]
pub struct LiveScheduler {
    shared: Arc<Mutex<SharedState>>,
    bus: EventBus,
    worker: Option<Arc<SchedulerWorkerGuard>>,
}

impl LiveScheduler {
    /// Create a live scheduler bound to `workspace` and `bus`.
    ///
    /// In unit tests (`cfg!(test)`), no background thread is spawned so tests
    /// never touch the user's real configuration or SQLite database.
    pub fn new(workspace: String, bus: EventBus) -> Self {
        let workspace = workspace.trim().to_string();
        let initial = SchedulerSnapshot {
            workspace: workspace.clone(),
            ..SchedulerSnapshot::default()
        };
        let shared = Arc::new(Mutex::new(SharedState {
            workspace,
            snapshot: initial,
            revision: 0,
            polled_revision: 0,
        }));
        let worker = (!cfg!(test))
            .then(|| spawn_worker(Arc::clone(&shared), bus.clone()))
            .flatten();
        Self {
            shared,
            bus,
            worker,
        }
    }

    /// Switch the active workspace and wake the worker immediately.
    pub fn set_workspace(&self, workspace: impl Into<String>) {
        let next = workspace.into().trim().to_string();
        if next.is_empty() {
            return;
        }
        let changed = {
            let mut guard = self.shared.lock().unwrap_or_else(|p| p.into_inner());
            if guard.workspace == next {
                false
            } else {
                guard.workspace.clone_from(&next);
                guard.snapshot = SchedulerSnapshot {
                    workspace: next,
                    ..SchedulerSnapshot::default()
                };
                guard.revision = guard.revision.wrapping_add(1);
                true
            }
        };
        if changed {
            self.bus.emit(CoreEvent::SchedulerUpdated);
            self.send_cmd(WorkerCommand::SetWorkspace);
        }
    }

    /// Request an immediate snapshot refresh without waiting for the 5s tick.
    pub fn request_refresh(&self) {
        self.send_cmd(WorkerCommand::Refresh);
    }

    /// Trigger `job_id` asynchronously on the background worker.
    pub fn trigger_now(&self, job_id: Uuid, dry_run: bool) {
        self.send_cmd(WorkerCommand::TriggerNow { job_id, dry_run });
    }

    /// Send a synthetic test webhook notification for `job_id` asynchronously.
    pub fn test_webhook(&self, job_id: Uuid) {
        self.send_cmd(WorkerCommand::TestWebhook { job_id });
    }

    /// Return a cloned copy of the latest [`SchedulerSnapshot`].
    pub fn snapshot(&self) -> SchedulerSnapshot {
        self.shared
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .snapshot
            .clone()
    }

    /// Copy the latest snapshot into `target` if the revision has advanced.
    pub fn poll(&self, target: &mut SchedulerSnapshot) -> bool {
        let mut guard = self.shared.lock().unwrap_or_else(|p| p.into_inner());
        if guard.revision == guard.polled_revision {
            return false;
        }
        target.clone_from(&guard.snapshot);
        guard.polled_revision = guard.revision;
        true
    }

    fn send_cmd(&self, cmd: WorkerCommand) {
        if let Some(worker) = &self.worker {
            let _ = worker.tx.send(cmd);
        }
    }

    #[cfg(test)]
    pub(crate) fn record_snapshot_for_test(
        &self,
        snapshot: SchedulerSnapshot,
        force: bool,
    ) -> bool {
        worker::apply_snapshot(&self.shared, &self.bus, snapshot, force)
    }
}

/// Build a [`SchedulerSnapshot`] synchronously from `db` without spawning threads.
pub fn build_snapshot(
    db: &Database,
    workspace: &str,
    now_utc: DateTime<Utc>,
    last_tick_at: Option<DateTime<Utc>>,
    last_tick_error: Option<String>,
) -> Result<SchedulerSnapshot> {
    let jobs_raw = db.list_scheduled_jobs()?;
    let recent_runs = db.list_schedule_runs(None, RECENT_RUNS_LIMIT)?;
    let mut latest_by_job = db.latest_runs_by_job()?;
    let active_runner_ids = db.active_runner_ids(now_utc)?;

    let mut runs_by_job: HashMap<Uuid, Vec<ScheduleRun>> = HashMap::new();
    let mut running_count = 0usize;
    for run in &recent_runs {
        if run.status == RunStatus::Running {
            running_count += 1;
        }
        runs_by_job.entry(run.job_id).or_default().push(run.clone());
    }
    let latest_failed = recent_runs.first().is_some_and(|r| r.status.is_failure());

    let mut jobs = Vec::with_capacity(jobs_raw.len());
    for job in jobs_raw {
        let human_schedule =
            cron::describe_human(job.schedule_kind, &job.schedule_expr, job.timezone);
        let next_runs = cron::next_runs(
            job.schedule_kind,
            &job.schedule_expr,
            job.timezone,
            now_utc,
            NEXT_RUNS_PREVIEW_COUNT,
        )
        .unwrap_or_default();
        let last_run = latest_by_job.remove(&job.id);
        jobs.push(ScheduledJobView {
            job,
            human_schedule,
            next_runs,
            last_run,
        });
    }
    jobs.sort_by(|a, b| {
        a.job
            .name
            .to_ascii_lowercase()
            .cmp(&b.job.name.to_ascii_lowercase())
            .then_with(|| a.job.name.cmp(&b.job.name))
            .then_with(|| a.job.id.cmp(&b.job.id))
    });

    Ok(SchedulerSnapshot {
        workspace: workspace.to_string(),
        jobs,
        recent_runs,
        runs_by_job,
        active_runner_ids,
        running_count,
        latest_failed,
        last_tick_at,
        last_tick_error,
    })
}

#[cfg(test)]
#[path = "../scheduler_live_tests.rs"]
mod tests;
