use super::{ClaimCycleOutcome, Database, ManualClaimOutcome};
use crate::config::AppConfig;
use crate::models::{
    AiAnalysisMode, ConcurrencyPolicy, JobAction, MAX_RETENTION_DAYS, MAX_RETENTION_RUNS_PER_JOB,
    MAX_TARGET_OUTPUT_BYTES, MissedRunPolicy, NotifyPolicy, RunStatus, ScheduleKind, ScheduleRun,
    ScheduleRunTarget, ScheduleTimezone, ScheduledJob, TargetRunStatus, TargetSelector,
    TriggerKind,
};
use crate::services::ai::synthesis::ErrorDiagnosisResult;
use chrono::{DateTime, Duration, TimeZone, Utc};
use tempfile::tempdir;
use uuid::Uuid;

fn open_db() -> (tempfile::TempDir, Database) {
    let dir = tempdir().unwrap();
    let cfg = AppConfig {
        database_path: dir.path().join("sched.db"),
        ..Default::default()
    };
    (dir, Database::new(&cfg).unwrap())
}

fn ts(hour: u32, min: u32, sec: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 28, hour, min, sec).unwrap()
}

fn sample_job(name: &str, now: DateTime<Utc>) -> ScheduledJob {
    ScheduledJob {
        id: Uuid::new_v4(),
        name: name.to_string(),
        description: "test job".into(),
        enabled: true,
        schedule_kind: ScheduleKind::Cron,
        schedule_expr: "*/5 * * * *".into(),
        timezone: ScheduleTimezone::Utc,
        next_run_at: Some(now),
        last_run_at: None,
        action: JobAction::Command {
            command: "uptime".into(),
            shell: None,
        },
        target: TargetSelector::AllHosts,
        allow_prod: false,
        allow_destructive: false,
        concurrency_policy: ConcurrencyPolicy::Skip,
        missed_run_policy: MissedRunPolicy::Skip,
        timeout_secs: 300,
        max_retries: 0,
        retry_backoff_secs: 30,
        ai_analysis_mode: AiAnalysisMode::Off,
        notify: NotifyPolicy::default(),
        created_at: now,
        updated_at: now,
    }
}

fn insert_run(
    db: &Database,
    job_id: Uuid,
    status: RunStatus,
    runner_id: &str,
    started_at: DateTime<Utc>,
    lease_expires_at: Option<DateTime<Utc>>,
) -> ScheduleRun {
    let term = status.is_terminal();
    let run = ScheduleRun {
        id: Uuid::new_v4(),
        job_id,
        trigger_kind: TriggerKind::Scheduled,
        status,
        attempt: 1,
        runner_id: runner_id.to_string(),
        lease_expires_at,
        started_at,
        finished_at: term.then_some(started_at + Duration::seconds(1)),
        duration_ms: term.then_some(1000),
        summary: String::new(),
        ai_diagnosis: None,
        error_message: None,
    };
    db.insert_schedule_run(&run).unwrap();
    run
}

fn get_job(db: &Database, key: &str) -> ScheduledJob {
    db.scheduled_job(key).unwrap().unwrap()
}

fn get_run(db: &Database, id: Uuid) -> ScheduleRun {
    db.schedule_run(&id.to_string()).unwrap().unwrap()
}

fn finish_ok(db: &Database, id: Uuid, at: DateTime<Utc>) {
    db.finish_schedule_run(id, RunStatus::Succeeded, at, 100, "ok", None, None)
        .unwrap();
}

#[test]
fn job_crud_and_validation() {
    let (_dir, db) = open_db();
    let now = ts(12, 0, 0);

    let mut bad = sample_job("   ", now);
    assert!(db.add_scheduled_job(&bad).is_err());
    bad.name = "bad\nname".into();
    assert!(db.add_scheduled_job(&bad).is_err());
    bad.name = "zero-timeout".into();
    bad.timeout_secs = 0;
    assert!(db.add_scheduled_job(&bad).is_err());

    let mut job = sample_job("health-check", now);
    db.add_scheduled_job(&job).unwrap();
    let dup = sample_job("health-check", now);
    assert!(db.add_scheduled_job(&dup).is_err());

    assert_eq!(
        db.scheduled_job("health-check").unwrap().as_ref(),
        Some(&job)
    );
    let jid = job.id.to_string();
    assert_eq!(db.scheduled_job(&jid).unwrap().as_ref(), Some(&job));
    assert_eq!(db.list_scheduled_jobs().unwrap().len(), 1);

    job.description = "updated".into();
    job.allow_prod = true;
    assert!(db.update_scheduled_job(&job).unwrap());
    let fetched = get_job(&db, "health-check");
    assert_eq!(fetched.description, "updated");
    assert!(fetched.allow_prod);

    let next = now + Duration::minutes(5);
    assert!(
        db.set_scheduled_job_enabled("health-check", false, None)
            .unwrap()
    );
    let dis = get_job(&db, "health-check");
    assert!(!dis.enabled && dis.next_run_at.is_none());

    assert!(
        db.set_scheduled_job_enabled(&jid, true, Some(next))
            .unwrap()
    );
    let en = get_job(&db, "health-check");
    assert!(en.enabled && en.next_run_at == Some(next));

    let run = insert_run(&db, job.id, RunStatus::Succeeded, "r1", now, None);
    assert_eq!(
        db.remove_scheduled_job("health-check").unwrap(),
        Some(job.id)
    );
    assert_eq!(db.remove_scheduled_job("health-check").unwrap(), None);
    assert!(db.schedule_run(&run.id.to_string()).unwrap().is_none());
}

#[test]
fn run_queries_prefix_lookup_and_output_cap() {
    let (_dir, db) = open_db();
    let now = ts(12, 0, 0);
    let job = sample_job("logs-job", now);
    db.add_scheduled_job(&job).unwrap();

    let id1 = Uuid::parse_str("11111111-aaaa-4000-8000-000000000001").unwrap();
    let id2 = Uuid::parse_str("11111111-bbbb-4000-8000-000000000002").unwrap();
    let exp1 = Some(now + Duration::seconds(60));
    let mut run1 = insert_run(&db, job.id, RunStatus::Running, "r-a", now, exp1);
    run1.id = id1;
    let mut run2 = run1.clone();
    run2.id = id2;
    run2.runner_id = "r-b".into();
    run2.started_at = now + Duration::seconds(10);
    run2.lease_expires_at = Some(now + Duration::seconds(70));
    db.insert_schedule_run(&run1).unwrap();
    db.insert_schedule_run(&run2).unwrap();

    let runners = db.active_runner_ids(now + Duration::seconds(65)).unwrap();
    assert_eq!(runners, vec!["r-b".to_string()]);
    assert_eq!(
        db.schedule_run(&id1.to_string()).unwrap(),
        Some(run1.clone())
    );
    assert_eq!(db.schedule_run("11111111-aaaa").unwrap(), Some(run1));
    assert!(
        db.schedule_run("11111111").is_err(),
        "ambiguous prefix must fail"
    );
    assert_eq!(db.schedule_run("deadbeef").unwrap(), None);

    let diag = ErrorDiagnosisResult {
        root_cause: "exit 1".into(),
        explanation: "failed".into(),
        suggested_fix: Some("check logs".into()),
        risk_level: "low".into(),
        redactions_applied: 0,
        used_llm: false,
    };
    let fin = now + Duration::seconds(12);
    db.finish_schedule_run(
        id2,
        RunStatus::Failed,
        fin,
        2000,
        "boom",
        Some(&diag),
        Some("exit 1"),
    )
    .unwrap();

    let latest = db.latest_runs_by_job().unwrap();
    assert_eq!(latest[&job.id].id, id2);
    assert_eq!(latest[&job.id].status, RunStatus::Failed);
    assert_eq!(db.list_schedule_runs(Some(job.id), 1).unwrap().len(), 1);

    let oversized = format!(
        "\x1b[31m{}\x1b[0m",
        "x".repeat(MAX_TARGET_OUTPUT_BYTES + 200)
    );
    let target = ScheduleRunTarget {
        id: Uuid::new_v4(),
        run_id: id2,
        target_name: "web-1".into(),
        connection_id: None,
        status: TargetRunStatus::Failed,
        exit_code: Some(1),
        duration_ms: Some(500),
        stdout_text: oversized,
        stderr_text: "ok".into(),
        truncated: false,
    };
    db.record_schedule_run_target(&target).unwrap();
    let targets = db.list_schedule_run_targets(id2).unwrap();
    assert_eq!(targets.len(), 1);
    assert!(targets[0].truncated);
    assert_eq!(targets[0].stdout_text.len(), MAX_TARGET_OUTPUT_BYTES);
    assert!(!targets[0].stdout_text.contains('\x1b'));
}

#[test]
fn stale_lease_reaper_and_orphaned_queue_recovery() {
    let (_dir, db) = open_db();
    let now = ts(12, 5, 0);

    let mut job_en = sample_job("enabled-queued", now + Duration::minutes(10));
    job_en.concurrency_policy = ConcurrencyPolicy::Queue;
    db.add_scheduled_job(&job_en).unwrap();

    let mut job_dis = sample_job("disabled-queued", now + Duration::minutes(10));
    job_dis.enabled = false;
    job_dis.next_run_at = None;
    db.add_scheduled_job(&job_dis).unwrap();

    let t5 = now - Duration::minutes(5);
    let exp_old = Some(now - Duration::seconds(1));
    let stale = insert_run(&db, job_en.id, RunStatus::Running, "dead", t5, exp_old);
    let q_old = insert_run(
        &db,
        job_en.id,
        RunStatus::Queued,
        "dead",
        now - Duration::minutes(3),
        None,
    );
    let q_new = insert_run(
        &db,
        job_en.id,
        RunStatus::Queued,
        "dead",
        now - Duration::minutes(2),
        None,
    );
    let q_dis = insert_run(
        &db,
        job_dis.id,
        RunStatus::Queued,
        "dead",
        now - Duration::minutes(4),
        None,
    );

    let out: ClaimCycleOutcome = db
        .claim_due_jobs("new-runner", now, |_, _| Ok(None))
        .unwrap();
    assert_eq!(out.reaped_stale, 1);
    assert_eq!(out.claimed.len(), 1);
    assert_eq!(out.claimed[0].run.id, q_old.id);
    assert_eq!(out.claimed[0].run.status, RunStatus::Running);
    assert_eq!(out.claimed[0].run.runner_id, "new-runner");
    assert_eq!(
        out.claimed[0].run.lease_expires_at,
        Some(now + Duration::seconds(60))
    );

    let reaped = get_run(&db, stale.id);
    assert_eq!(reaped.status, RunStatus::Failed);
    let msg = "runner lease expired (process terminated or system suspended)";
    assert_eq!(reaped.error_message.as_deref(), Some(msg));
    assert_eq!(get_run(&db, q_new.id).status, RunStatus::Queued);
    assert_eq!(get_run(&db, q_dis.id).status, RunStatus::Queued);
}

#[test]
fn missed_run_policies_skip_and_wake_catchup() {
    let (_dir, db) = open_db();
    let now = ts(12, 10, 0);

    let mut skip_job = sample_job("skip-overdue", now - Duration::seconds(121));
    skip_job.missed_run_policy = MissedRunPolicy::Skip;
    let mut grace_job = sample_job("within-grace", now - Duration::seconds(120));
    grace_job.missed_run_policy = MissedRunPolicy::Skip;
    let mut wake_job = sample_job("wake-catchup", now - Duration::seconds(300));
    wake_job.missed_run_policy = MissedRunPolicy::RunOnceOnWake;
    for j in [&skip_job, &grace_job, &wake_job] {
        db.add_scheduled_job(j).unwrap();
    }

    let slot = now + Duration::minutes(5);
    let out = db
        .claim_due_jobs("runner-1", now, |_, _| Ok(Some(slot)))
        .unwrap();
    assert_eq!(out.skipped_missed, 1);
    assert_eq!(out.claimed.len(), 2);

    let c_grace = out
        .claimed
        .iter()
        .find(|c| c.job.id == grace_job.id)
        .unwrap();
    assert_eq!(c_grace.run.trigger_kind, TriggerKind::Scheduled);
    assert_eq!(c_grace.job.next_run_at, Some(slot));

    let c_wake = out
        .claimed
        .iter()
        .find(|c| c.job.id == wake_job.id)
        .unwrap();
    assert_eq!(c_wake.run.trigger_kind, TriggerKind::WakeCatchup);
    assert_eq!(c_wake.job.next_run_at, Some(slot));

    let skipped = get_job(&db, "skip-overdue");
    assert_eq!(skipped.next_run_at, Some(slot));
    assert_eq!(skipped.last_run_at, None);
    assert!(
        db.list_schedule_runs(Some(skip_job.id), 10)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn concurrency_policies_skip_queue_cancel_and_lease_extend() {
    let (_dir, db) = open_db();
    let now = ts(12, 0, 0);
    let next = now + Duration::minutes(5);

    let mut j_skip = sample_job("c-skip", now);
    j_skip.concurrency_policy = ConcurrencyPolicy::Skip;
    let mut j_queue = sample_job("c-queue", now);
    j_queue.concurrency_policy = ConcurrencyPolicy::Queue;
    let mut j_cancel = sample_job("c-cancel", now);
    j_cancel.concurrency_policy = ConcurrencyPolicy::CancelPrevious;

    let old_start = now - Duration::seconds(30);
    let old_exp = Some(now + Duration::seconds(30));
    for j in [&j_skip, &j_queue, &j_cancel] {
        db.add_scheduled_job(j).unwrap();
        insert_run(
            &db,
            j.id,
            RunStatus::Running,
            "runner-old",
            old_start,
            old_exp,
        );
    }

    let out = db
        .claim_due_jobs("runner-new", now, |_, _| Ok(Some(next)))
        .unwrap();
    assert_eq!(out.skipped_overlap, 1);
    assert_eq!(out.queued, 1);
    assert_eq!(out.claimed.len(), 1);
    assert_eq!(out.claimed[0].job.id, j_cancel.id);

    let skip_runs = db.list_schedule_runs(Some(j_skip.id), 10).unwrap();
    assert_eq!(skip_runs[0].status, RunStatus::SkippedOverlap);

    let cancel_runs = db.list_schedule_runs(Some(j_cancel.id), 10).unwrap();
    let cancelled = cancel_runs
        .iter()
        .find(|r| r.status == RunStatus::Cancelled)
        .unwrap();
    let reason = "superseded by new scheduled run (cancel_previous)";
    assert_eq!(cancelled.error_message.as_deref(), Some(reason));
    assert!(
        !db.extend_run_lease(cancelled.id, "runner-old", now)
            .unwrap()
    );

    let new_id = out.claimed[0].run.id;
    assert!(!db.extend_run_lease(new_id, "wrong-runner", now).unwrap());
    let ext_at = now + Duration::seconds(10);
    assert!(db.extend_run_lease(new_id, "runner-new", ext_at).unwrap());
    assert_eq!(
        get_run(&db, new_id).lease_expires_at,
        Some(now + Duration::seconds(70))
    );

    assert!(
        db.claim_next_queued_run(j_queue.id, "runner-new", now)
            .unwrap()
            .is_none()
    );
    let q_runs = db.list_schedule_runs(Some(j_queue.id), 10).unwrap();
    let active_q = q_runs
        .iter()
        .find(|r| r.status == RunStatus::Running)
        .unwrap();
    finish_ok(&db, active_q.id, now);
    let t_drain = now + Duration::seconds(1);
    let drained = db
        .claim_next_queued_run(j_queue.id, "runner-new", t_drain)
        .unwrap()
        .unwrap();
    assert_eq!(drained.run.status, RunStatus::Running);
    assert_eq!(drained.run.runner_id, "runner-new");
}

#[test]
fn once_job_consumption_vs_manual_run_preservation() {
    let (_dir, db) = open_db();
    let now = ts(12, 0, 0);
    let future = now + Duration::minutes(10);

    let mut once_job = sample_job("once-pending", future);
    once_job.schedule_kind = ScheduleKind::Once;
    once_job.schedule_expr = future.to_rfc3339();
    db.add_scheduled_job(&once_job).unwrap();

    for trig in [TriggerKind::DryRun, TriggerKind::Manual, TriggerKind::Mcp] {
        let res = db.claim_manual_run(&once_job, trig, "manual", now).unwrap();
        let ManualClaimOutcome::Claimed(run) = res else {
            panic!("expected Claimed for {trig:?}");
        };
        finish_ok(&db, run.id, now);
    }
    let preserved = get_job(&db, "once-pending");
    assert!(preserved.enabled && preserved.next_run_at == Some(future));

    let out = db.claim_due_jobs("sched", future, |_, _| Ok(None)).unwrap();
    assert_eq!(out.claimed.len(), 1);
    assert!(!out.claimed[0].job.enabled && out.claimed[0].job.next_run_at.is_none());

    let past = now - Duration::minutes(5);
    let mut once_missed = sample_job("once-missed", past);
    once_missed.schedule_kind = ScheduleKind::Once;
    once_missed.schedule_expr = past.to_rfc3339();
    once_missed.missed_run_policy = MissedRunPolicy::Skip;
    db.add_scheduled_job(&once_missed).unwrap();

    let out2 = db.claim_due_jobs("sched", now, |_, _| Ok(None)).unwrap();
    assert_eq!(out2.skipped_missed, 1);
    assert!(out2.claimed.is_empty());
    let dis = get_job(&db, "once-missed");
    assert!(!dis.enabled && dis.next_run_at.is_none());
    let missed_runs = db.list_schedule_runs(Some(once_missed.id), 10).unwrap();
    assert!(missed_runs.is_empty());
}

#[test]
fn prune_schedule_runs_enforces_200_count_and_90_day_retention() {
    let (_dir, db) = open_db();
    let now = ts(12, 0, 0);
    let job = sample_job("prune-job", now);
    db.add_scheduled_job(&job).unwrap();

    for i in 0..205 {
        let at = now - Duration::minutes(i);
        insert_run(&db, job.id, RunStatus::Succeeded, "r", at, None);
    }
    let old = now - Duration::days(MAX_RETENTION_DAYS + 1);
    let old_term = insert_run(&db, job.id, RunStatus::Failed, "r", old, None);
    let older = old - Duration::days(5);
    let lease = Some(now + Duration::seconds(60));
    let old_run = insert_run(&db, job.id, RunStatus::Running, "r", older, lease);
    let old_q = insert_run(&db, job.id, RunStatus::Queued, "r", older, None);

    assert_eq!(db.prune_schedule_runs(now).unwrap(), 6);
    let remaining = db.list_schedule_runs(Some(job.id), 500).unwrap();
    assert_eq!(remaining.len(), MAX_RETENTION_RUNS_PER_JOB + 2);
    assert!(remaining.iter().any(|r| r.id == old_run.id));
    assert!(remaining.iter().any(|r| r.id == old_q.id));
    assert!(!remaining.iter().any(|r| r.id == old_term.id));
}
