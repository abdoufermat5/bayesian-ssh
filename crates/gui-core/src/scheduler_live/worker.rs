//! Background worker thread and snapshot diffing for [`super::LiveScheduler`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::Result;
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::Database;
use bayesian_ssh::models::{RunStatus, ScheduledJob, TriggerKind};
use bayesian_ssh::services::scheduler::{
    TriggerOutcome, runner_id, test_job_webhook, tick_once, trigger_job_now,
};
use chrono::{DateTime, Utc};
use tracing::warn;
use uuid::Uuid;

use super::{SchedulerSnapshot, SharedState, build_snapshot};
use crate::events::{CoreEvent, EventBus, ToastLevel};

const TICK_INTERVAL: Duration = Duration::from_secs(5);

pub(super) enum WorkerCommand {
    SetWorkspace,
    Refresh,
    TriggerNow { job_id: Uuid, dry_run: bool },
    TestWebhook { job_id: Uuid },
    Shutdown,
}

pub(super) struct SchedulerWorkerGuard {
    pub(super) tx: mpsc::Sender<WorkerCommand>,
    shutdown: Arc<AtomicBool>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for SchedulerWorkerGuard {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        let _ = self.tx.send(WorkerCommand::Shutdown);
        // Drop rather than blocking UI teardown on an in-flight SSH execution.
        let _ = self.join.lock().unwrap_or_else(|p| p.into_inner()).take();
    }
}

pub(super) fn spawn_worker(
    shared: Arc<Mutex<SharedState>>,
    bus: EventBus,
) -> Option<Arc<SchedulerWorkerGuard>> {
    let (tx, rx) = mpsc::channel();
    let shutdown = Arc::new(AtomicBool::new(false));
    let worker_shutdown = Arc::clone(&shutdown);
    match std::thread::Builder::new()
        .name("bssh-scheduler".into())
        .spawn(move || worker_loop(shared, bus, rx, worker_shutdown))
    {
        Ok(handle) => Some(Arc::new(SchedulerWorkerGuard {
            tx,
            shutdown,
            join: Mutex::new(Some(handle)),
        })),
        Err(err) => {
            warn!(error = %err, "failed to spawn scheduler background thread");
            None
        }
    }
}

struct WorkerCtx {
    shared: Arc<Mutex<SharedState>>,
    bus: EventBus,
    runner: String,
    rt: tokio::runtime::Runtime,
}

impl WorkerCtx {
    fn workspace(&self) -> String {
        self.shared
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .workspace
            .clone()
    }

    fn toast(&self, level: ToastLevel, message: String) {
        self.bus.emit(CoreEvent::Toast { level, message });
    }

    fn publish_error(&self, ws: &str, tick_at: Option<DateTime<Utc>>, error: String, force: bool) {
        let mut snap = {
            let guard = self.shared.lock().unwrap_or_else(|p| p.into_inner());
            if guard.snapshot.workspace == ws {
                guard.snapshot.clone()
            } else {
                SchedulerSnapshot {
                    workspace: ws.to_string(),
                    ..SchedulerSnapshot::default()
                }
            }
        };
        snap.last_tick_at = tick_at;
        snap.last_tick_error = Some(error);
        apply_snapshot(&self.shared, &self.bus, snap, force);
    }

    fn publish_from_db(
        &self,
        ws: &str,
        db: &Database,
        tick_at: Option<DateTime<Utc>>,
        tick_error: Option<String>,
        force: bool,
    ) {
        match build_snapshot(db, ws, Utc::now(), tick_at, tick_error) {
            Ok(snap) => {
                apply_snapshot(&self.shared, &self.bus, snap, force);
            }
            Err(err) => self.publish_error(ws, tick_at, err.to_string(), force),
        }
    }

    fn tick(&self) {
        let ws = self.workspace();
        let now = Utc::now();
        match open_workspace_db(&ws) {
            Ok((config, db)) => {
                let (err, active) = match self.rt.block_on(tick_once(&db, &config, &self.runner)) {
                    Ok(o) => {
                        let active = o.claimed > 0
                            || o.reaped_stale > 0
                            || o.skipped_missed > 0
                            || o.skipped_overlap > 0
                            || o.queued > 0
                            || !o.completed_runs.is_empty();
                        (None, active)
                    }
                    Err(e) => (Some(e.to_string()), false),
                };
                self.publish_from_db(&ws, &db, Some(now), err, active);
            }
            Err(e) => self.publish_error(&ws, Some(now), e.to_string(), false),
        }
    }

    fn refresh(&self, force: bool) {
        let (ws, tick_at, prev_err) = {
            let g = self.shared.lock().unwrap_or_else(|p| p.into_inner());
            (
                g.workspace.clone(),
                g.snapshot.last_tick_at,
                g.snapshot.last_tick_error.clone(),
            )
        };
        match open_workspace_db(&ws) {
            Ok((_, db)) => self.publish_from_db(&ws, &db, tick_at, prev_err, force),
            Err(e) => self.publish_error(&ws, tick_at, e.to_string(), force),
        }
    }

    fn trigger_now(&self, job_id: Uuid, dry_run: bool) {
        let (config, db, job) = match load_workspace_job(&self.workspace(), job_id) {
            Ok(triple) => triple,
            Err(e) => {
                self.toast(ToastLevel::Error, e.to_string());
                self.refresh(true);
                return;
            }
        };
        let kind = if dry_run {
            TriggerKind::DryRun
        } else {
            TriggerKind::Manual
        };
        let (level, msg) =
            match self
                .rt
                .block_on(trigger_job_now(&db, &config, &job, kind, &self.runner))
            {
                Ok(TriggerOutcome::Started(run)) => {
                    format_run_toast(&job.name, dry_run, run.status, &run.summary)
                }
                Ok(TriggerOutcome::Queued(_)) => (
                    ToastLevel::Info,
                    format!("Job '{}' queued behind an active run", job.name),
                ),
                Ok(TriggerOutcome::SkippedOverlap(_)) => (
                    ToastLevel::Warning,
                    format!(
                        "Job '{}' skipped due to an active overlapping run",
                        job.name
                    ),
                ),
                Err(e) => (
                    ToastLevel::Error,
                    format!("Failed to trigger job '{}': {e}", job.name),
                ),
            };
        self.toast(level, msg);
        self.refresh(true);
    }

    fn test_webhook(&self, job_id: Uuid) {
        let (config, _db, job) = match load_workspace_job(&self.workspace(), job_id) {
            Ok(triple) => triple,
            Err(e) => return self.toast(ToastLevel::Error, e.to_string()),
        };
        let (level, msg) = match self.rt.block_on(test_job_webhook(&config, &job)) {
            Ok(()) => (
                ToastLevel::Success,
                format!("Test webhook sent for '{}'", job.name),
            ),
            Err(e) => (
                ToastLevel::Error,
                format!("Test webhook failed for '{}': {e}", job.name),
            ),
        };
        self.toast(level, msg);
    }
}

fn worker_loop(
    shared: Arc<Mutex<SharedState>>,
    bus: EventBus,
    rx: mpsc::Receiver<WorkerCommand>,
    shutdown: Arc<AtomicBool>,
) {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            warn!(error = %err, "failed to initialize scheduler tokio runtime");
            return;
        }
    };
    let ctx = WorkerCtx {
        shared,
        bus,
        runner: runner_id(),
        rt,
    };
    if !shutdown.load(Ordering::Acquire) {
        ctx.refresh(false);
    }
    while !shutdown.load(Ordering::Acquire) {
        match rx.recv_timeout(TICK_INTERVAL) {
            Ok(WorkerCommand::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(WorkerCommand::SetWorkspace) => ctx.refresh(true),
            Ok(WorkerCommand::Refresh) => ctx.refresh(false),
            Ok(WorkerCommand::TriggerNow { job_id, dry_run }) => ctx.trigger_now(job_id, dry_run),
            Ok(WorkerCommand::TestWebhook { job_id }) => ctx.test_webhook(job_id),
            Err(RecvTimeoutError::Timeout) if !shutdown.load(Ordering::Acquire) => ctx.tick(),
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

fn open_workspace_db(workspace: &str) -> Result<(AppConfig, Database)> {
    let config = AppConfig::load(Some(workspace.to_string()))?;
    let db = Database::new(&config)?;
    Ok((config, db))
}

fn load_workspace_job(
    workspace: &str,
    job_id: Uuid,
) -> Result<(AppConfig, Database, ScheduledJob)> {
    let (config, db) = open_workspace_db(workspace)?;
    let job = db
        .scheduled_job(&job_id.to_string())?
        .ok_or_else(|| anyhow::anyhow!("Scheduled job {job_id} was not found"))?;
    Ok((config, db, job))
}

pub(super) fn apply_snapshot(
    shared: &Arc<Mutex<SharedState>>,
    bus: &EventBus,
    next: SchedulerSnapshot,
    force_emit: bool,
) -> bool {
    let should_emit = {
        let mut guard = shared.lock().unwrap_or_else(|p| p.into_inner());
        if guard.workspace != next.workspace {
            return false;
        }
        let changed = force_emit || snapshot_changed(&guard.snapshot, &next);
        guard.snapshot = next;
        if changed {
            guard.revision = guard.revision.wrapping_add(1);
        }
        changed
    };
    if should_emit {
        bus.emit(CoreEvent::SchedulerUpdated);
    }
    should_emit
}

fn snapshot_changed(prev: &SchedulerSnapshot, next: &SchedulerSnapshot) -> bool {
    prev.workspace != next.workspace
        || prev.running_count != next.running_count
        || prev.latest_failed != next.latest_failed
        || prev.last_tick_error != next.last_tick_error
        || prev.active_runner_ids != next.active_runner_ids
        || prev.recent_runs != next.recent_runs
        || prev.jobs.len() != next.jobs.len()
        || prev.jobs.iter().zip(next.jobs.iter()).any(|(a, b)| {
            a.job != b.job
                || a.human_schedule != b.human_schedule
                || a.next_runs != b.next_runs
                || a.last_run != b.last_run
        })
}

fn format_run_toast(
    job_name: &str,
    dry_run: bool,
    status: RunStatus,
    summary: &str,
) -> (ToastLevel, String) {
    let prefix = if dry_run { "Dry run for " } else { "Job " };
    let level = if status.is_failure() {
        ToastLevel::Error
    } else if dry_run {
        ToastLevel::Info
    } else {
        ToastLevel::Success
    };
    let trimmed = summary.trim();
    let msg = if trimmed.is_empty() {
        format!("{prefix}'{job_name}' finished ({status})")
    } else {
        format!("{prefix}'{job_name}' ({status}): {trimmed}")
    };
    (level, msg)
}
