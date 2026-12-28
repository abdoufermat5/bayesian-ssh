//! Integration tests for scheduler multi-runner concurrency, lease recovery,
//! overlap/missed-run policies, guardrails, output capping, retention pruning,
//! and webhook URL validation.

use std::sync::{Arc, Barrier};
use std::thread;

use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::{Database, ManualClaimOutcome};
use bayesian_ssh::models::{
    AiAnalysisMode, ConcurrencyPolicy, JobAction, MissedRunPolicy, NotifyPolicy,
    OVERDUE_GRACE_SECS, RunStatus, ScheduleKind, ScheduleRun, ScheduleTimezone, ScheduledJob,
    TargetSelector, TriggerKind,
};
use bayesian_ssh::services::scheduler::cron;
use chrono::{DateTime, Duration, Utc};
use tempfile::{TempDir, tempdir};
use uuid::Uuid;

mod guardrails;

fn setup_db() -> (TempDir, AppConfig, Database) {
    let dir = tempdir().expect("create tempdir");
    let config = AppConfig {
        database_path: dir.path().join("scheduler-concurrency.db"),
        ..Default::default()
    };
    let db = Database::new(&config).expect("init wal sqlite db");
    (dir, config, db)
}

fn next_slot(job: &ScheduledJob, after: DateTime<Utc>) -> anyhow::Result<Option<DateTime<Utc>>> {
    cron::next_run_after(job.schedule_kind, &job.schedule_expr, job.timezone, after)
}

fn make_job(
    name: &str,
    next_run_at: Option<DateTime<Utc>>,
    concurrency_policy: ConcurrencyPolicy,
    missed_run_policy: MissedRunPolicy,
    target: TargetSelector,
) -> ScheduledJob {
    let now = Utc::now();
    ScheduledJob {
        id: Uuid::new_v4(),
        name: name.into(),
        description: String::new(),
        enabled: true,
        schedule_kind: ScheduleKind::Cron,
        schedule_expr: "*/5 * * * *".into(),
        timezone: ScheduleTimezone::Utc,
        next_run_at,
        last_run_at: None,
        action: JobAction::Command {
            command: "echo ok".into(),
            shell: None,
        },
        target,
        allow_prod: false,
        allow_destructive: false,
        concurrency_policy,
        missed_run_policy,
        timeout_secs: 60,
        max_retries: 0,
        retry_backoff_secs: 15,
        ai_analysis_mode: AiAnalysisMode::Off,
        notify: NotifyPolicy::default(),
        created_at: now,
        updated_at: now,
    }
}

fn make_run(
    job_id: Uuid,
    status: RunStatus,
    runner_id: &str,
    started_at: DateTime<Utc>,
    lease_expires_at: Option<DateTime<Utc>>,
) -> ScheduleRun {
    let finished_at = status.is_terminal().then_some(started_at);
    ScheduleRun {
        id: Uuid::new_v4(),
        job_id,
        trigger_kind: TriggerKind::Scheduled,
        status,
        attempt: 1,
        runner_id: runner_id.into(),
        lease_expires_at,
        started_at,
        finished_at,
        duration_ms: finished_at.map(|_| 10),
        summary: String::new(),
        ai_diagnosis: None,
        error_message: None,
    }
}

#[test]
fn multi_runner_claim_due_jobs_prevents_double_firing() {
    let (_dir, config, db) = setup_db();
    let now = Utc::now();
    let job = make_job(
        "single-fire-job",
        Some(now - Duration::seconds(5)),
        ConcurrencyPolicy::Skip,
        MissedRunPolicy::RunOnceOnWake,
        TargetSelector::WorkspaceLocal,
    );
    db.add_scheduled_job(&job).expect("insert due job");

    const RUNNERS: usize = 6;
    let barrier = Arc::new(Barrier::new(RUNNERS));
    let handles: Vec<_> = (0..RUNNERS)
        .map(|i| {
            let cfg = config.clone();
            let barrier = Arc::clone(&barrier);
            thread::spawn(move || {
                let runner_db = Database::new(&cfg).expect("open runner db connection");
                let runner = format!("runner-{i}");
                barrier.wait();
                runner_db
                    .claim_due_jobs(&runner, now, next_slot)
                    .expect("claim_due_jobs succeeds under WAL contention")
            })
        })
        .collect();

    let total_claimed: usize = handles
        .into_iter()
        .map(|h| h.join().expect("runner thread completes").claimed.len())
        .sum();
    assert_eq!(
        total_claimed, 1,
        "exactly one runner must claim the due job"
    );
    let runs = db.list_schedule_runs(Some(job.id), 10).expect("list runs");
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].status, RunStatus::Running);
}

#[test]
fn stale_lease_reaper_fails_expired_run_and_reclaims_due_job() {
    let (_dir, _config, db) = setup_db();
    let now = Utc::now();
    let job = make_job(
        "stale-reaper-job",
        Some(now - Duration::seconds(5)),
        ConcurrencyPolicy::Skip,
        MissedRunPolicy::Skip,
        TargetSelector::WorkspaceLocal,
    );
    db.add_scheduled_job(&job).expect("insert job");

    let stale = make_run(
        job.id,
        RunStatus::Running,
        "dead-runner",
        now - Duration::seconds(90),
        Some(now - Duration::seconds(10)),
    );
    db.insert_schedule_run(&stale).expect("insert stale run");

    let outcome = db
        .claim_due_jobs("live-runner", now, next_slot)
        .expect("reap and claim");
    assert_eq!(outcome.reaped_stale, 1);
    assert_eq!(outcome.claimed.len(), 1);
    assert_ne!(outcome.claimed[0].run.id, stale.id);
    assert_eq!(outcome.claimed[0].run.runner_id, "live-runner");

    let reaped = db
        .schedule_run(&stale.id.to_string())
        .expect("load stale run")
        .expect("stale run still present");
    assert_eq!(reaped.status, RunStatus::Failed);
    assert!(reaped.lease_expires_at.is_none());
    assert!(reaped.finished_at.is_some());
}

#[test]
fn concurrency_policies_cover_skip_queue_and_cancel_previous() {
    let (_dir, _config, db) = setup_db();
    let now = Utc::now();
    let future = now + Duration::minutes(10);
    let lease = Some(now + Duration::seconds(120));

    // Skip policy records SkippedOverlap when an active run exists.
    let skip_job = make_job(
        "skip-job",
        Some(future),
        ConcurrencyPolicy::Skip,
        MissedRunPolicy::Skip,
        TargetSelector::WorkspaceLocal,
    );
    db.add_scheduled_job(&skip_job).expect("insert skip job");
    db.insert_schedule_run(&make_run(
        skip_job.id,
        RunStatus::Running,
        "runner-a",
        now,
        lease,
    ))
    .expect("insert active run");
    let skip_res = db
        .claim_manual_run(&skip_job, TriggerKind::Manual, "runner-b", now)
        .expect("skip claim");
    assert!(
        matches!(skip_res, ManualClaimOutcome::SkippedOverlap(r) if r.status == RunStatus::SkippedOverlap)
    );

    // Queue policy enqueues, blocks promotion while active, then promotes cleanly.
    let queue_job = make_job(
        "queue-job",
        Some(future),
        ConcurrencyPolicy::Queue,
        MissedRunPolicy::Skip,
        TargetSelector::WorkspaceLocal,
    );
    db.add_scheduled_job(&queue_job).expect("insert queue job");
    let queue_active = make_run(queue_job.id, RunStatus::Running, "runner-a", now, lease);
    db.insert_schedule_run(&queue_active)
        .expect("insert active queue run");
    let queued_run = match db
        .claim_manual_run(&queue_job, TriggerKind::Manual, "runner-b", now)
        .expect("queue claim")
    {
        ManualClaimOutcome::Queued(run) => run,
        other => panic!("expected Queued, got {other:?}"),
    };
    assert_eq!(queued_run.status, RunStatus::Queued);
    assert!(
        db.claim_next_queued_run(queue_job.id, "runner-c", now)
            .expect("blocked promo")
            .is_none()
    );
    db.finish_schedule_run(
        queue_active.id,
        RunStatus::Succeeded,
        now,
        50,
        "done",
        None,
        None,
    )
    .expect("finish active");
    let promoted = db
        .claim_next_queued_run(queue_job.id, "runner-c", now)
        .expect("promote")
        .expect("promoted run");
    assert_eq!(
        (
            promoted.run.id,
            promoted.run.status,
            promoted.run.runner_id.as_str()
        ),
        (queued_run.id, RunStatus::Running, "runner-c")
    );
    db.finish_schedule_run(
        promoted.run.id,
        RunStatus::Succeeded,
        now,
        20,
        "done",
        None,
        None,
    )
    .expect("finish promoted");

    // Orphaned queue recovery promotes a queued run when no active run exists.
    let orphan = make_run(queue_job.id, RunStatus::Queued, "dead-runner", now, None);
    db.insert_schedule_run(&orphan).expect("insert orphan");
    let recovered = db
        .claim_due_jobs("runner-d", now, next_slot)
        .expect("recover orphan");
    assert_eq!(recovered.claimed.len(), 1);
    assert_eq!(
        (
            recovered.claimed[0].run.id,
            recovered.claimed[0].run.runner_id.as_str()
        ),
        (orphan.id, "runner-d")
    );

    // CancelPrevious cancels prior running run and invalidates its lease extension.
    let cancel_job = make_job(
        "cancel-job",
        Some(future),
        ConcurrencyPolicy::CancelPrevious,
        MissedRunPolicy::Skip,
        TargetSelector::WorkspaceLocal,
    );
    db.add_scheduled_job(&cancel_job)
        .expect("insert cancel job");
    let old_run = make_run(cancel_job.id, RunStatus::Running, "old-runner", now, lease);
    db.insert_schedule_run(&old_run).expect("insert old run");
    let new_run = match db
        .claim_manual_run(&cancel_job, TriggerKind::Manual, "new-runner", now)
        .expect("cancel claim")
    {
        ManualClaimOutcome::Claimed(run) => run,
        other => panic!("expected Claimed, got {other:?}"),
    };
    let old_after = db
        .schedule_run(&old_run.id.to_string())
        .expect("load old")
        .expect("old exists");
    assert_eq!(old_after.status, RunStatus::Cancelled);
    assert!(
        !db.extend_run_lease(old_run.id, "old-runner", now)
            .expect("old lease")
    );
    assert!(
        db.extend_run_lease(new_run.id, "new-runner", now)
            .expect("new lease")
    );
}

#[test]
fn missed_run_policies_handle_overdue_jobs() {
    let (_dir, _config, db) = setup_db();
    let now = Utc::now();
    let overdue_at = now - Duration::seconds(OVERDUE_GRACE_SECS + 60);

    let skip_job = make_job(
        "missed-skip",
        Some(overdue_at),
        ConcurrencyPolicy::Skip,
        MissedRunPolicy::Skip,
        TargetSelector::WorkspaceLocal,
    );
    let catchup_job = make_job(
        "missed-catchup",
        Some(overdue_at),
        ConcurrencyPolicy::Skip,
        MissedRunPolicy::RunOnceOnWake,
        TargetSelector::WorkspaceLocal,
    );
    db.add_scheduled_job(&skip_job)
        .expect("insert missed skip job");
    db.add_scheduled_job(&catchup_job)
        .expect("insert missed catchup job");

    let outcome = db
        .claim_due_jobs("runner-wake", now, next_slot)
        .expect("claim overdue jobs");
    assert_eq!(outcome.skipped_missed, 1);
    assert_eq!(outcome.claimed.len(), 1);
    assert_eq!(outcome.claimed[0].job.id, catchup_job.id);
    assert_eq!(
        outcome.claimed[0].run.trigger_kind,
        TriggerKind::WakeCatchup
    );

    let skip_after = db
        .scheduled_job(&skip_job.id.to_string())
        .expect("load skip job")
        .expect("skip exists");
    assert!(skip_after.next_run_at.is_some_and(|t| t > now));
    assert!(
        db.list_schedule_runs(Some(skip_job.id), 5)
            .expect("list skip runs")
            .is_empty()
    );
}
