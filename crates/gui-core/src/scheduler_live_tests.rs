use super::*;
use bayesian_ssh::models::{
    AiAnalysisMode, ConcurrencyPolicy, JobAction, MissedRunPolicy, NotifyPolicy, ScheduleKind,
    SchedulePreset, ScheduleTimezone, TargetSelector,
};
use chrono::Duration as ChronoDuration;
use tempfile::tempdir;

fn temp_db() -> (tempfile::TempDir, Database) {
    let dir = tempdir().expect("tempdir");
    let mut cfg = AppConfig::default_for_env("test");
    cfg.database_path = dir.path().join("scheduler-live.db");
    let db = Database::new(&cfg).expect("init db");
    (dir, db)
}

fn sample_job(
    name: &str,
    kind: ScheduleKind,
    expr: &str,
    tz: ScheduleTimezone,
    now: DateTime<Utc>,
) -> ScheduledJob {
    ScheduledJob {
        id: Uuid::new_v4(),
        name: name.to_string(),
        description: String::new(),
        enabled: true,
        schedule_kind: kind,
        schedule_expr: expr.to_string(),
        timezone: tz,
        next_run_at: Some(now + ChronoDuration::minutes(5)),
        last_run_at: None,
        action: JobAction::Command {
            command: "uptime".to_string(),
            shell: None,
        },
        target: TargetSelector::AllHosts,
        allow_prod: false,
        allow_destructive: false,
        concurrency_policy: ConcurrencyPolicy::Skip,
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

fn sample_run(
    job_id: Uuid,
    status: RunStatus,
    runner: &str,
    started_at: DateTime<Utc>,
    lease_expires_at: Option<DateTime<Utc>>,
) -> ScheduleRun {
    let finished_at = status
        .is_terminal()
        .then(|| started_at + ChronoDuration::seconds(2));
    ScheduleRun {
        id: Uuid::new_v4(),
        job_id,
        trigger_kind: TriggerKind::Scheduled,
        status,
        attempt: 1,
        runner_id: runner.to_string(),
        lease_expires_at,
        started_at,
        finished_at,
        duration_ms: finished_at.map(|_| 2000),
        summary: format!("status={status}"),
        ai_diagnosis: None,
        error_message: status.is_failure().then(|| "boom".to_string()),
    }
}

#[test]
fn build_snapshot_empty_db_returns_clean_defaults() {
    let (_dir, db) = temp_db();
    let now = Utc::now();
    let snap = build_snapshot(&db, "default", now, None, None).expect("snapshot");

    assert_eq!(snap.workspace, "default");
    assert!(snap.jobs.is_empty());
    assert!(snap.recent_runs.is_empty());
    assert!(snap.runs_by_job.is_empty());
    assert!(snap.active_runner_ids.is_empty());
    assert_eq!(snap.running_count, 0);
    assert!(!snap.latest_failed);
    assert!(snap.last_tick_at.is_none());
    assert!(snap.last_tick_error.is_none());
}

#[test]
fn build_snapshot_sorts_jobs_and_populates_schedule_previews() {
    let (_dir, db) = temp_db();
    let now = DateTime::from_timestamp(1_767_225_600, 0).expect("timestamp");
    let once_ts = (now + ChronoDuration::hours(2)).to_rfc3339();

    let zebra = sample_job(
        "Zebra",
        ScheduleKind::Cron,
        "*/10 * * * *",
        ScheduleTimezone::Utc,
        now,
    );
    let alpha = sample_job(
        "alpha",
        ScheduleKind::Preset,
        SchedulePreset::Hourly.as_str(),
        ScheduleTimezone::Utc,
        now,
    );
    let beta = sample_job(
        "Beta",
        ScheduleKind::Once,
        &once_ts,
        ScheduleTimezone::Utc,
        now,
    );

    db.add_scheduled_job(&zebra).expect("add zebra");
    db.add_scheduled_job(&alpha).expect("add alpha");
    db.add_scheduled_job(&beta).expect("add beta");

    let snap = build_snapshot(
        &db,
        "staging",
        now,
        Some(now),
        Some("transient".to_string()),
    )
    .expect("snapshot");

    let names: Vec<&str> = snap.jobs.iter().map(|v| v.job.name.as_str()).collect();
    assert_eq!(names, vec!["alpha", "Beta", "Zebra"]);
    assert_eq!(snap.workspace, "staging");
    assert_eq!(snap.last_tick_at, Some(now));
    assert_eq!(snap.last_tick_error.as_deref(), Some("transient"));

    assert_eq!(
        snap.jobs[0].human_schedule,
        cron::describe_human(
            ScheduleKind::Preset,
            SchedulePreset::Hourly.as_str(),
            ScheduleTimezone::Utc
        )
    );
    assert_eq!(snap.jobs[0].next_runs.len(), NEXT_RUNS_PREVIEW_COUNT);
    assert_eq!(snap.jobs[1].next_runs.len(), 1);
    assert_eq!(snap.jobs[2].next_runs.len(), NEXT_RUNS_PREVIEW_COUNT);
    assert_eq!(snap.jobs[2].human_schedule, "Every 10 minutes (UTC)");
}

#[test]
fn build_snapshot_groups_runs_tracks_running_count_and_active_runners() {
    let (_dir, db) = temp_db();
    let now = DateTime::from_timestamp(1_767_225_600, 0).expect("timestamp");
    let job_a = sample_job(
        "alpha",
        ScheduleKind::Cron,
        "*/5 * * * *",
        ScheduleTimezone::Utc,
        now,
    );
    let job_b = sample_job(
        "beta",
        ScheduleKind::Cron,
        "*/15 * * * *",
        ScheduleTimezone::Utc,
        now,
    );
    db.add_scheduled_job(&job_a).expect("add job_a");
    db.add_scheduled_job(&job_b).expect("add job_b");

    let run_a1 = sample_run(
        job_a.id,
        RunStatus::Failed,
        "runner-old",
        now - ChronoDuration::minutes(10),
        None,
    );
    let run_a2 = sample_run(
        job_a.id,
        RunStatus::Running,
        "runner-live",
        now - ChronoDuration::seconds(10),
        Some(now + ChronoDuration::seconds(50)),
    );
    let run_b1 = sample_run(
        job_b.id,
        RunStatus::Running,
        "runner-stale",
        now - ChronoDuration::minutes(5),
        Some(now - ChronoDuration::seconds(5)),
    );

    db.insert_schedule_run(&run_a1).expect("insert a1");
    db.insert_schedule_run(&run_a2).expect("insert a2");
    db.insert_schedule_run(&run_b1).expect("insert b1");

    let snap = build_snapshot(&db, "prod", now, Some(now), None).expect("snapshot");

    assert_eq!(snap.running_count, 2);
    assert_eq!(snap.active_runner_ids, vec!["runner-live".to_string()]);
    assert!(!snap.latest_failed);

    let runs_a = snap.runs_by_job.get(&job_a.id).expect("runs for job_a");
    assert_eq!(runs_a.len(), 2);
    assert_eq!(runs_a[0].id, run_a2.id);
    assert_eq!(runs_a[1].id, run_a1.id);

    let view_a = snap
        .jobs
        .iter()
        .find(|v| v.job.id == job_a.id)
        .expect("view_a");
    assert_eq!(view_a.last_run.as_ref().map(|r| r.id), Some(run_a2.id));
}

#[test]
fn build_snapshot_sets_latest_failed_from_most_recent_run() {
    let (_dir, db) = temp_db();
    let now = DateTime::from_timestamp(1_767_225_600, 0).expect("timestamp");
    let job = sample_job(
        "health",
        ScheduleKind::Cron,
        "*/5 * * * *",
        ScheduleTimezone::Utc,
        now,
    );
    db.add_scheduled_job(&job).expect("add job");

    db.insert_schedule_run(&sample_run(
        job.id,
        RunStatus::Failed,
        "r1",
        now - ChronoDuration::minutes(3),
        None,
    ))
    .expect("insert failed");
    assert!(
        build_snapshot(&db, "default", now, None, None)
            .expect("snap1")
            .latest_failed
    );

    db.insert_schedule_run(&sample_run(
        job.id,
        RunStatus::Succeeded,
        "r1",
        now - ChronoDuration::minutes(2),
        None,
    ))
    .expect("insert ok");
    assert!(
        !build_snapshot(&db, "default", now, None, None)
            .expect("snap2")
            .latest_failed
    );

    db.insert_schedule_run(&sample_run(
        job.id,
        RunStatus::TimedOut,
        "r1",
        now - ChronoDuration::minutes(1),
        None,
    ))
    .expect("insert timeout");
    assert!(
        build_snapshot(&db, "default", now, None, None)
            .expect("snap3")
            .latest_failed
    );
}

#[test]
fn poll_tracks_revisions_and_ignores_timestamp_only_updates() {
    let bus = EventBus::new();
    let mut rx = bus.subscribe();
    let scheduler = LiveScheduler::new("default".to_string(), bus);
    let mut target = SchedulerSnapshot::default();

    assert!(!scheduler.poll(&mut target));

    let t1 = DateTime::from_timestamp(1_767_225_600, 0).expect("t1");
    let snap1 = SchedulerSnapshot {
        workspace: "default".to_string(),
        latest_failed: true,
        last_tick_at: Some(t1),
        ..SchedulerSnapshot::default()
    };
    assert!(scheduler.record_snapshot_for_test(snap1, false));
    assert!(matches!(rx.try_recv(), Ok(CoreEvent::SchedulerUpdated)));

    assert!(scheduler.poll(&mut target));
    assert!(target.latest_failed);
    assert_eq!(target.last_tick_at, Some(t1));
    assert!(!scheduler.poll(&mut target));

    let t2 = t1 + ChronoDuration::seconds(5);
    let snap_ts_only = SchedulerSnapshot {
        last_tick_at: Some(t2),
        ..target.clone()
    };
    assert!(!scheduler.record_snapshot_for_test(snap_ts_only, false));
    assert!(!scheduler.poll(&mut target));
    assert_eq!(scheduler.snapshot().last_tick_at, Some(t2));
    assert!(rx.try_recv().is_err());

    let snap_err = SchedulerSnapshot {
        last_tick_error: Some("db locked".to_string()),
        ..scheduler.snapshot()
    };
    assert!(scheduler.record_snapshot_for_test(snap_err, false));
    assert!(scheduler.poll(&mut target));
    assert_eq!(target.last_tick_error.as_deref(), Some("db locked"));
}

#[test]
fn set_workspace_updates_snapshot_and_advances_revision() {
    let bus = EventBus::new();
    let mut rx = bus.subscribe();
    let scheduler = LiveScheduler::new("default".to_string(), bus);
    let mut target = SchedulerSnapshot::default();

    scheduler.set_workspace("   ");
    assert!(!scheduler.poll(&mut target));

    scheduler.set_workspace(" prod ");
    assert!(matches!(rx.try_recv(), Ok(CoreEvent::SchedulerUpdated)));
    assert!(scheduler.poll(&mut target));
    assert_eq!(target.workspace, "prod");
    assert!(!scheduler.poll(&mut target));
}
