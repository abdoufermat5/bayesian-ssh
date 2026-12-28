//! Integration tests for the `bssh-gui-core` scheduler bridge, snapshot builder,
//! live workspace/revision polling, isolated secret-store webhook lifecycle,
//! and workspace/dock module parity.

use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::Database;
use bayesian_ssh::models::{
    AiAnalysisMode, ConcurrencyPolicy, JobAction, MissedRunPolicy, NotifyPolicy, RunStatus,
    ScheduleKind, SchedulePreset, ScheduleRun, ScheduleRunTarget, ScheduleTimezone, ScheduledJob,
    TargetRunStatus, TargetSelector, TriggerKind,
};
use bayesian_ssh::services::inventory::secrets::SourceSecretStore;
use bayesian_ssh::services::scheduler::{cron, notify};
use bssh_gui_core::{
    CoreEvent, DockItemId, EnabledModules, EventBus, LiveScheduler, SchedulerSnapshot,
    WorkspaceMode, scheduler_live,
};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use tempfile::tempdir;
use uuid::Uuid;

fn temp_env() -> (tempfile::TempDir, Database, SourceSecretStore) {
    let dir = tempdir().expect("tempdir");
    let mut cfg = AppConfig::default_for_env("test");
    cfg.database_path = dir.path().join("scheduler-bridge.db");
    let db = Database::new(&cfg).expect("open temp sqlite db");
    let store = SourceSecretStore::with_dir(dir.path().join("credentials"), false);
    (dir, db, store)
}

fn make_job(
    name: &str,
    kind: ScheduleKind,
    expr: &str,
    tz: ScheduleTimezone,
    now: DateTime<Utc>,
) -> ScheduledJob {
    ScheduledJob {
        id: Uuid::new_v4(),
        name: name.to_string(),
        description: format!("job {name}"),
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

fn make_run(
    job_id: Uuid,
    status: RunStatus,
    runner: &str,
    started_at: DateTime<Utc>,
    lease_expires_at: Option<DateTime<Utc>>,
) -> ScheduleRun {
    let finished_at = status
        .is_terminal()
        .then(|| started_at + ChronoDuration::seconds(3));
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
        duration_ms: finished_at.map(|_| 3000),
        summary: format!("run={status}"),
        ai_diagnosis: None,
        error_message: status.is_failure().then(|| "target failed".to_string()),
    }
}

#[test]
fn build_snapshot_populates_jobs_runs_counts_and_next_run_previews() {
    let (_dir, db, _store) = temp_env();
    let now = DateTime::from_timestamp(1_767_225_600, 0).expect("valid timestamp");
    let once_at = (now + ChronoDuration::hours(3)).to_rfc3339();

    let cron_job = make_job(
        "Zebra-audit",
        ScheduleKind::Cron,
        "*/15 * * * *",
        ScheduleTimezone::Utc,
        now,
    );
    let preset_job = make_job(
        "alpha-sync",
        ScheduleKind::Preset,
        SchedulePreset::Hourly.as_str(),
        ScheduleTimezone::Utc,
        now,
    );
    let once_job = make_job(
        "beta-once",
        ScheduleKind::Once,
        &once_at,
        ScheduleTimezone::Utc,
        now,
    );

    db.add_scheduled_job(&cron_job).expect("add cron job");
    db.add_scheduled_job(&preset_job).expect("add preset job");
    db.add_scheduled_job(&once_job).expect("add once job");

    let run_old_fail = make_run(
        preset_job.id,
        RunStatus::Failed,
        "runner-prev",
        now - ChronoDuration::minutes(12),
        None,
    );
    let run_active = make_run(
        preset_job.id,
        RunStatus::Running,
        "runner-active",
        now - ChronoDuration::seconds(15),
        Some(now + ChronoDuration::seconds(45)),
    );
    let run_stale = make_run(
        cron_job.id,
        RunStatus::Running,
        "runner-stale",
        now - ChronoDuration::minutes(4),
        Some(now - ChronoDuration::seconds(10)),
    );
    db.insert_schedule_run(&run_old_fail)
        .expect("insert failed run");
    db.insert_schedule_run(&run_active)
        .expect("insert active run");
    db.insert_schedule_run(&run_stale)
        .expect("insert stale run");

    let tick_at = now - ChronoDuration::seconds(2);
    let snap = scheduler_live::build_snapshot(
        &db,
        "prod-eu",
        now,
        Some(tick_at),
        Some("warn: transient".to_string()),
    )
    .expect("build snapshot");

    assert_eq!(snap.workspace, "prod-eu");
    assert_eq!(snap.last_tick_at, Some(tick_at));
    assert_eq!(snap.last_tick_error.as_deref(), Some("warn: transient"));

    let ordered_names: Vec<&str> = snap.jobs.iter().map(|v| v.job.name.as_str()).collect();
    assert_eq!(
        ordered_names,
        vec!["alpha-sync", "beta-once", "Zebra-audit"]
    );
    assert_eq!(snap.jobs[0].next_runs.len(), 5);
    assert_eq!(snap.jobs[1].next_runs.len(), 1);
    assert_eq!(snap.jobs[2].next_runs.len(), 5);
    assert_eq!(snap.jobs[2].human_schedule, "Every 15 minutes (UTC)");
    assert!(
        snap.jobs[0]
            .next_runs
            .windows(2)
            .all(|pair| pair[0] < pair[1]),
        "next_runs previews must be strictly increasing"
    );

    assert_eq!(snap.running_count, 2);
    assert_eq!(snap.active_runner_ids, vec!["runner-active".to_string()]);
    assert!(!snap.latest_failed);

    let alpha_runs = snap.runs_by_job.get(&preset_job.id).expect("alpha runs");
    assert_eq!(alpha_runs.len(), 2);
    assert_eq!(alpha_runs[0].id, run_active.id);
    assert_eq!(alpha_runs[1].id, run_old_fail.id);
    assert_eq!(
        snap.jobs[0].last_run.as_ref().map(|r| r.id),
        Some(run_active.id)
    );
}

#[test]
fn build_snapshot_tracks_latest_failed_transitions_and_run_targets() {
    let (_dir, db, _store) = temp_env();
    let now = DateTime::from_timestamp(1_767_225_600, 0).expect("valid timestamp");
    let job = make_job(
        "health-check",
        ScheduleKind::Cron,
        "*/5 * * * *",
        ScheduleTimezone::Utc,
        now,
    );
    db.add_scheduled_job(&job).expect("add job");

    let failed = make_run(
        job.id,
        RunStatus::Failed,
        "r1",
        now - ChronoDuration::minutes(3),
        None,
    );
    db.insert_schedule_run(&failed).expect("insert failed");
    db.record_schedule_run_target(&ScheduleRunTarget {
        id: Uuid::new_v4(),
        run_id: failed.id,
        target_name: "web-01".to_string(),
        connection_id: None,
        status: TargetRunStatus::Failed,
        exit_code: Some(1),
        duration_ms: Some(250),
        stdout_text: String::new(),
        stderr_text: "connection refused".to_string(),
        truncated: false,
    })
    .expect("record run target");

    let snap1 = scheduler_live::build_snapshot(&db, "default", now, None, None).expect("snap1");
    assert!(snap1.latest_failed);
    let targets = db
        .list_schedule_run_targets(failed.id)
        .expect("list run targets");
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].target_name, "web-01");
    assert_eq!(targets[0].status, TargetRunStatus::Failed);

    let ok = make_run(
        job.id,
        RunStatus::Succeeded,
        "r1",
        now - ChronoDuration::minutes(1),
        None,
    );
    db.insert_schedule_run(&ok).expect("insert ok");
    let snap2 = scheduler_live::build_snapshot(&db, "default", now, None, None).expect("snap2");
    assert!(!snap2.latest_failed);
}

#[test]
fn isolated_scheduler_crud_and_webhook_secret_lifecycle() {
    let (_dir, db, store) = temp_env();
    let now = Utc::now();

    // Create + normalize + validate HTTPS webhook URL + store secret ref and values.
    let mut job = make_job(
        "nightly-backup",
        ScheduleKind::Preset,
        "@daily",
        ScheduleTimezone::Utc,
        now,
    );
    job.schedule_expr = cron::normalize_schedule_input(job.schedule_kind, &job.schedule_expr, now)
        .expect("normalize preset");
    assert_eq!(job.schedule_expr, SchedulePreset::Daily0200.as_str());
    job.next_run_at =
        cron::next_run_after(job.schedule_kind, &job.schedule_expr, job.timezone, now)
            .expect("next run");
    assert!(job.next_run_at.is_some());

    let webhook_url = "https://hooks.example.com/scheduler";
    notify::validate_webhook_url(webhook_url, false).expect("https URL allowed");
    assert!(notify::validate_webhook_url("http://127.0.0.1:8080/hook", false).is_err());
    assert!(notify::validate_webhook_url("http://127.0.0.1:8080/hook", true).is_ok());

    job.notify.enabled = true;
    job.notify.secret_ref = Some(notify::webhook_secret_ref(job.id));
    db.add_scheduled_job(&job).expect("insert job");
    store
        .set(job.id, notify::WEBHOOK_URL_FIELD, webhook_url)
        .expect("store webhook url");
    store
        .set(job.id, notify::WEBHOOK_BEARER_FIELD, "bearer-initial")
        .expect("store bearer");

    let fetched = db
        .scheduled_job(&job.id.to_string())
        .expect("read job")
        .expect("job present");
    assert_eq!(
        fetched.notify.secret_ref.as_deref(),
        Some(notify::webhook_secret_ref(job.id).as_str())
    );
    assert_eq!(
        store
            .get(job.id, notify::WEBHOOK_URL_FIELD)
            .expect("get url")
            .as_deref()
            .map(String::as_str),
        Some(webhook_url)
    );
    assert_eq!(
        store
            .get(job.id, notify::WEBHOOK_BEARER_FIELD)
            .expect("get bearer")
            .as_deref()
            .map(String::as_str),
        Some("bearer-initial")
    );

    // Update bearer + toggle disabled clears next_run_at.
    job.description = "updated description".to_string();
    job.updated_at = Utc::now();
    assert!(db.update_scheduled_job(&job).expect("update job"));
    store
        .set(job.id, notify::WEBHOOK_BEARER_FIELD, "")
        .expect("clear bearer");
    assert!(
        store
            .get(job.id, notify::WEBHOOK_BEARER_FIELD)
            .expect("read cleared bearer")
            .is_none_or(|v| v.is_empty())
    );

    assert!(
        db.set_scheduled_job_enabled(&job.id.to_string(), false, None)
            .expect("disable job")
    );
    let disabled = db
        .scheduled_job(&job.id.to_string())
        .expect("read disabled")
        .expect("present");
    assert!(!disabled.enabled);
    assert!(disabled.next_run_at.is_none());

    // Delete job + purge associated secret material.
    let removed = db
        .remove_scheduled_job(&job.id.to_string())
        .expect("remove job");
    assert_eq!(removed, Some(job.id));
    store.delete_source(job.id).expect("delete secrets");
    assert!(
        db.scheduled_job(&job.id.to_string())
            .expect("confirm deleted")
            .is_none()
    );
    assert!(
        store
            .get(job.id, notify::WEBHOOK_URL_FIELD)
            .expect("url removed")
            .is_none()
    );

    // Past one-shot schedule is rejected for enabled jobs.
    let past_iso = (now - ChronoDuration::hours(1)).to_rfc3339();
    let past_next = cron::next_run_after(ScheduleKind::Once, &past_iso, ScheduleTimezone::Utc, now)
        .expect("parse past once");
    assert!(past_next.is_none());
}

#[test]
fn live_scheduler_set_workspace_emits_event_and_advances_poll() {
    let bus = EventBus::new();
    let mut rx = bus.subscribe();
    // Leading-dot names fail AppConfig::validate_env_name before any env dir or DB is created.
    let scheduler = LiveScheduler::new(".bridge-initial".to_string(), bus);
    let mut target = SchedulerSnapshot::default();

    assert_eq!(scheduler.snapshot().workspace, ".bridge-initial");
    assert!(!scheduler.poll(&mut target));

    // Whitespace and no-op switches must not emit events or advance revisions.
    scheduler.set_workspace("   ");
    scheduler.set_workspace(".bridge-initial");
    assert!(rx.try_recv().is_err());
    assert!(!scheduler.poll(&mut target));

    // Switching workspace resets snapshot, emits SchedulerUpdated, and advances poll.
    scheduler.set_workspace(" .bridge-staging ");
    assert!(matches!(rx.try_recv(), Ok(CoreEvent::SchedulerUpdated)));
    assert!(scheduler.poll(&mut target));
    assert_eq!(target.workspace, ".bridge-staging");
    assert!(target.jobs.is_empty());
    assert!(!scheduler.poll(&mut target));
}

#[test]
fn scheduler_workspace_mode_dock_item_and_module_flag_parity() {
    let mut modules = EnabledModules::default();
    assert!(modules.scheduler);
    assert!(modules.is_mode_enabled(WorkspaceMode::Scheduler));
    assert!(modules.is_dock_item_enabled(DockItemId::Scheduler));
    assert_eq!(WorkspaceMode::Scheduler.label(), "Scheduler");
    assert_eq!(WorkspaceMode::Scheduler.shortcut(), "8");
    assert!(DockItemId::ALL.contains(&DockItemId::Scheduler));

    modules.scheduler = false;
    assert!(!modules.is_mode_enabled(WorkspaceMode::Scheduler));
    assert!(!modules.is_dock_item_enabled(DockItemId::Scheduler));

    let encoded = serde_json::to_string(&modules).expect("serialize modules");
    let decoded: EnabledModules = serde_json::from_str(&encoded).expect("deserialize modules");
    assert!(!decoded.scheduler);
    assert!(!decoded.is_mode_enabled(WorkspaceMode::Scheduler));
    assert!(!decoded.is_dock_item_enabled(DockItemId::Scheduler));
}
