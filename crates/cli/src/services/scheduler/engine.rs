//! Scheduler orchestration engine: due-job claiming, lease heartbeats,
//! post-mortem diagnosis, notifications, queue draining, and daemon loop.

use std::sync::OnceLock;
use std::time::Duration;

use anyhow::Result;
use chrono::Utc;
use tokio::sync::watch;
use tokio::time::{MissedTickBehavior, interval, sleep};
use tracing::{error, info, warn};
use uuid::Uuid;

use crate::config::AppConfig;
use crate::database::{Database, ManualClaimOutcome};
use crate::models::{HEARTBEAT_INTERVAL_SECS, ScheduleRun, ScheduledJob, TriggerKind};

use super::ai;
use super::cron;
use super::executors::execute_job_run;
use super::notify;

/// Summary of a single [`tick_once`] pass across claiming, execution, and pruning.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TickOutcome {
    pub claimed: usize,
    pub reaped_stale: usize,
    pub skipped_missed: usize,
    pub skipped_overlap: usize,
    pub queued: usize,
    pub completed_runs: Vec<ScheduleRun>,
    pub pruned_runs: usize,
}

/// Result of manually or MCP-triggering a scheduled job via [`trigger_job_now`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TriggerOutcome {
    Started(ScheduleRun),
    Queued(ScheduleRun),
    SkippedOverlap(ScheduleRun),
}

/// Return a process-stable unique runner identifier formatted as
/// `<hostname>:<pid>:<instance_uuid>`.
pub fn runner_id() -> String {
    static INSTANCE_UUID: OnceLock<Uuid> = OnceLock::new();
    let uuid = *INSTANCE_UUID.get_or_init(Uuid::new_v4);
    let host = whoami::fallible::hostname()
        .ok()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "unknown".to_string());
    format!("{host}:{}:{uuid}", std::process::id())
}

/// Claim and execute all due scheduled jobs, drain queued follow-ups, and
/// prune expired historical run records.
pub async fn tick_once(db: &Database, config: &AppConfig, runner: &str) -> Result<TickOutcome> {
    let claim = db.claim_due_jobs(runner, Utc::now(), |job, after| {
        cron::next_run_after(job.schedule_kind, &job.schedule_expr, job.timezone, after)
    })?;

    let mut outcome = TickOutcome {
        claimed: claim.claimed.len(),
        reaped_stale: claim.reaped_stale,
        skipped_missed: claim.skipped_missed,
        skipped_overlap: claim.skipped_overlap,
        queued: claim.queued,
        completed_runs: Vec::with_capacity(claim.claimed.len()),
        pruned_runs: 0,
    };

    for claimed in claim.claimed {
        let job_id = claimed.job.id;
        let finished =
            execute_claimed_run(db, config, &claimed.job, claimed.run, runner, false).await?;
        outcome.completed_runs.push(finished);
        drain_queued_runs(db, config, job_id, runner, &mut outcome.completed_runs).await?;
    }

    outcome.pruned_runs = db.prune_schedule_runs(Utc::now())?;
    Ok(outcome)
}

/// Immediately trigger `job` according to its concurrency policy (or as a
/// non-mutating `DryRun`), executing any claimed run and draining its queue.
pub async fn trigger_job_now(
    db: &Database,
    config: &AppConfig,
    job: &ScheduledJob,
    trigger_kind: TriggerKind,
    runner: &str,
) -> Result<TriggerOutcome> {
    match db.claim_manual_run(job, trigger_kind, runner, Utc::now())? {
        ManualClaimOutcome::Queued(run) => Ok(TriggerOutcome::Queued(run)),
        ManualClaimOutcome::SkippedOverlap(run) => Ok(TriggerOutcome::SkippedOverlap(run)),
        ManualClaimOutcome::Claimed(run) => {
            let dry_run = trigger_kind == TriggerKind::DryRun;
            let finished = execute_claimed_run(db, config, job, run, runner, dry_run).await?;
            if !dry_run {
                let mut drained = Vec::new();
                drain_queued_runs(db, config, job.id, runner, &mut drained).await?;
            }
            Ok(TriggerOutcome::Started(finished))
        }
    }
}

/// Send a synthetic test notification to the webhook configured for `job`.
pub async fn test_job_webhook(config: &AppConfig, job: &ScheduledJob) -> Result<()> {
    notify::send_test_webhook(config, job).await
}

/// Run the background scheduler loop every `interval_secs.max(1)` seconds until
/// `shutdown_rx` signals `true`/closes or SIGINT/SIGTERM is received.
pub async fn run_daemon(
    config: AppConfig,
    interval_secs: u64,
    mut shutdown_rx: watch::Receiver<bool>,
) -> Result<()> {
    if *shutdown_rx.borrow() {
        return Ok(());
    }

    // Validate database accessibility on startup before entering the tick loop.
    drop(Database::new(&config)?);

    let runner = runner_id();
    let tick_interval = Duration::from_secs(interval_secs.max(1));
    info!(
        runner = %runner,
        interval_secs = tick_interval.as_secs(),
        "starting scheduler daemon"
    );

    #[cfg(unix)]
    let mut sigterm =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();

    loop {
        match Database::new(&config) {
            Ok(db) => {
                if let Err(err) = tick_once(&db, &config, &runner).await {
                    error!(runner = %runner, error = %err, "scheduler tick failed");
                }
            }
            Err(err) => {
                error!(runner = %runner, error = %err, "failed to open scheduler database");
            }
        }

        if *shutdown_rx.borrow() {
            break;
        }

        let delay = sleep(tick_interval);
        tokio::pin!(delay);

        let should_stop = loop {
            #[cfg(unix)]
            if let Some(ref mut term) = sigterm {
                tokio::select! {
                    _ = &mut delay => break false,
                    res = shutdown_rx.changed() => {
                        if res.is_err() || *shutdown_rx.borrow() {
                            break true;
                        }
                    }
                    _ = tokio::signal::ctrl_c() => break true,
                    _ = term.recv() => break true,
                }
                continue;
            }

            tokio::select! {
                _ = &mut delay => break false,
                res = shutdown_rx.changed() => {
                    if res.is_err() || *shutdown_rx.borrow() {
                        break true;
                    }
                }
                _ = tokio::signal::ctrl_c() => break true,
            }
        };

        if should_stop {
            break;
        }
    }

    info!(runner = %runner, "scheduler daemon stopped");
    Ok(())
}

async fn drain_queued_runs(
    db: &Database,
    config: &AppConfig,
    job_id: Uuid,
    runner: &str,
    completed_runs: &mut Vec<ScheduleRun>,
) -> Result<()> {
    while let Some(next_claimed) = db.claim_next_queued_run(job_id, runner, Utc::now())? {
        let finished = execute_claimed_run(
            db,
            config,
            &next_claimed.job,
            next_claimed.run,
            runner,
            false,
        )
        .await?;
        completed_runs.push(finished);
    }
    Ok(())
}

async fn execute_claimed_run(
    db: &Database,
    config: &AppConfig,
    job: &ScheduledJob,
    run: ScheduleRun,
    runner: &str,
    dry_run: bool,
) -> Result<ScheduleRun> {
    if !dry_run
        && !db.extend_run_lease(run.id, runner, Utc::now())?
        && let Some(existing) = db.schedule_run(&run.id.to_string())?
    {
        return Ok(existing);
    }

    let (cancel_tx, cancel_rx) = watch::channel(false);
    let exec_fut = execute_job_run(db, config, job, run.id, dry_run, cancel_rx);
    tokio::pin!(exec_fut);

    let mut hb = interval(Duration::from_secs(HEARTBEAT_INTERVAL_SECS));
    hb.set_missed_tick_behavior(MissedTickBehavior::Delay);
    hb.tick().await;

    let mut lease_lost = false;
    let outcome = loop {
        tokio::select! {
            outcome = &mut exec_fut => break outcome,
            _ = hb.tick() => {
                if !dry_run && !lease_lost {
                    match db.extend_run_lease(run.id, runner, Utc::now()) {
                        Ok(true) => {}
                        Ok(false) => {
                            lease_lost = true;
                            let _ = cancel_tx.send(true);
                        }
                        Err(err) => {
                            warn!(
                                job_id = %job.id,
                                run_id = %run.id,
                                error = %err,
                                "failed to extend scheduler run lease"
                            );
                        }
                    }
                }
            }
        }
    };

    let mut persisted_targets = Vec::with_capacity(outcome.targets.len());
    for target in &outcome.targets {
        let mut t = target.clone();
        t.run_id = run.id;
        db.record_schedule_run_target(&t)?;
        persisted_targets.push(t);
    }

    // Preserve external terminal transitions (e.g. CancelPrevious or stale lease reaper).
    if let Some(existing) = db.schedule_run(&run.id.to_string())?
        && existing.status.is_terminal()
    {
        return Ok(existing);
    }

    let finished_at = Utc::now();
    let duration_ms = (finished_at - run.started_at).num_milliseconds().max(0);

    let mut finished_run = run.clone();
    finished_run.status = outcome.status;
    finished_run.lease_expires_at = None;
    finished_run.finished_at = Some(finished_at);
    finished_run.duration_ms = Some(duration_ms);
    finished_run.summary = outcome.summary.clone();
    finished_run.error_message = outcome.error_message.clone();

    let ai_diagnosis = if dry_run {
        None
    } else {
        ai::analyze_run_post_mortem(job, &finished_run, &persisted_targets, config, &[]).await
    };
    finished_run.ai_diagnosis = ai_diagnosis.clone();

    db.finish_schedule_run(
        run.id,
        outcome.status,
        finished_at,
        duration_ms,
        &outcome.summary,
        ai_diagnosis.as_ref(),
        outcome.error_message.as_deref(),
    )?;

    if !dry_run
        && let Err(err) =
            notify::dispatch_notifications(config, job, &finished_run, &persisted_targets).await
    {
        warn!(
            job_id = %job.id,
            run_id = %run.id,
            error = %err,
            "failed to dispatch scheduler notification"
        );
    }

    Ok(finished_run)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        AiAnalysisMode, ConcurrencyPolicy, JobAction, MissedRunPolicy, NotifyPolicy, RunStatus,
        ScheduleKind, ScheduleTimezone, TargetSelector,
    };
    use chrono::Duration as ChronoDuration;
    use tempfile::tempdir;

    fn test_config(dir: &std::path::Path) -> AppConfig {
        AppConfig {
            database_path: dir.join("engine.db"),
            ..Default::default()
        }
    }

    fn sample_job(now: chrono::DateTime<Utc>, policy: ConcurrencyPolicy) -> ScheduledJob {
        ScheduledJob {
            id: Uuid::new_v4(),
            name: "engine-test-job".into(),
            description: String::new(),
            enabled: true,
            schedule_kind: ScheduleKind::Cron,
            schedule_expr: "*/5 * * * *".into(),
            timezone: ScheduleTimezone::Utc,
            next_run_at: Some(now + ChronoDuration::minutes(5)),
            last_run_at: None,
            action: JobAction::Command {
                command: "echo ok".into(),
                shell: None,
            },
            target: TargetSelector::AllHosts,
            allow_prod: false,
            allow_destructive: false,
            concurrency_policy: policy,
            missed_run_policy: MissedRunPolicy::Skip,
            timeout_secs: 60,
            max_retries: 0,
            retry_backoff_secs: 5,
            ai_analysis_mode: AiAnalysisMode::Off,
            notify: NotifyPolicy::default(),
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn runner_id_is_stable_and_well_formed() {
        let a = runner_id();
        let b = runner_id();
        assert_eq!(a, b);
        let parts: Vec<&str> = a.rsplitn(3, ':').collect();
        assert_eq!(parts.len(), 3);
        assert!(Uuid::parse_str(parts[0]).is_ok());
        assert_eq!(parts[1], std::process::id().to_string());
        assert!(!parts[2].is_empty());
    }

    #[tokio::test]
    async fn tick_once_on_empty_db_returns_zeroes() {
        let dir = tempdir().unwrap();
        let cfg = test_config(dir.path());
        let db = Database::new(&cfg).unwrap();
        let outcome = tick_once(&db, &cfg, &runner_id()).await.unwrap();
        assert_eq!(outcome, TickOutcome::default());
    }

    #[tokio::test]
    async fn trigger_job_now_honors_skip_and_queue_without_executing() {
        let dir = tempdir().unwrap();
        let cfg = test_config(dir.path());
        let db = Database::new(&cfg).unwrap();
        let now = Utc::now();

        let skip_job = sample_job(now, ConcurrencyPolicy::Skip);
        db.add_scheduled_job(&skip_job).unwrap();
        db.insert_schedule_run(&ScheduleRun {
            id: Uuid::new_v4(),
            job_id: skip_job.id,
            trigger_kind: TriggerKind::Scheduled,
            status: RunStatus::Running,
            attempt: 1,
            runner_id: "other-runner".into(),
            lease_expires_at: Some(now + ChronoDuration::seconds(60)),
            started_at: now,
            finished_at: None,
            duration_ms: None,
            summary: String::new(),
            ai_diagnosis: None,
            error_message: None,
        })
        .unwrap();

        let out = trigger_job_now(&db, &cfg, &skip_job, TriggerKind::Manual, "runner-a")
            .await
            .unwrap();
        assert!(matches!(out, TriggerOutcome::SkippedOverlap(_)));

        let mut queue_job = skip_job.clone();
        queue_job.concurrency_policy = ConcurrencyPolicy::Queue;
        db.update_scheduled_job(&queue_job).unwrap();
        let out = trigger_job_now(&db, &cfg, &queue_job, TriggerKind::Mcp, "runner-a")
            .await
            .unwrap();
        assert!(matches!(out, TriggerOutcome::Queued(_)));
    }

    #[tokio::test]
    async fn run_daemon_stops_on_shutdown_signal() {
        let dir = tempdir().unwrap();
        let cfg = test_config(dir.path());
        let (tx, rx) = watch::channel(false);
        let handle = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(25)).await;
            let _ = tx.send(true);
        });
        run_daemon(cfg, 60, rx).await.unwrap();
        handle.await.unwrap();
    }
}
