use bayesian_ssh::models::{
    ConcurrencyPolicy, Connection, MAX_RETENTION_DAYS, MAX_RETENTION_RUNS_PER_JOB,
    MAX_TARGET_OUTPUT_BYTES, MissedRunPolicy, PendingChange, RunStatus, ScheduleRunTarget, Snippet,
    SnippetRisk, TargetRunStatus, TargetSelector, TriggerKind, cap_and_strip_output,
};
use bayesian_ssh::services::scheduler::{
    ResolvedTargets, TriggerOutcome, evaluate_job_guardrails, trigger_job_now, validate_webhook_url,
};
use chrono::{Duration, Utc};
use uuid::Uuid;

use super::{make_job, make_run, setup_db};

#[tokio::test]
async fn guardrail_refusals_and_dry_run_skip_ssh_connections() {
    let (_dir, config, db) = setup_db();
    let run_id = Uuid::new_v4();

    let mut prod_conn = Connection::new("prod-api".into(), "192.0.2.1".into(), "ops".into(), 22);
    prod_conn.tags.push("prod".into());
    let mut pending_conn = Connection::new("chg-api".into(), "192.0.2.2".into(), "ops".into(), 22);
    pending_conn.pending_change = Some(PendingChange::detect(&pending_conn, Utc::now()));
    let safe_conn = Connection::new("dev-api".into(), "192.0.2.3".into(), "ops".into(), 22);
    db.add_connection(&safe_conn).expect("insert safe conn");

    let resolved = ResolvedTargets {
        connections: vec![prod_conn, pending_conn, safe_conn.clone()],
        pre_rejected_targets: Vec::new(),
    };
    let job = make_job(
        "guardrail-job",
        None,
        ConcurrencyPolicy::Skip,
        MissedRunPolicy::Skip,
        TargetSelector::Hosts(vec![safe_conn.id]),
    );

    let eval = evaluate_job_guardrails(&job, run_id, &resolved, None, "staging");
    assert!(eval.job_blocked_reason.is_none());
    assert_eq!(eval.allowed_connections.len(), 1);
    assert_eq!(eval.allowed_connections[0].id, safe_conn.id);
    assert!(
        eval.blocked_targets
            .iter()
            .any(|t| t.target_name == "prod-api" && t.status == TargetRunStatus::ProdBlocked)
    );
    assert!(
        eval.blocked_targets.iter().any(
            |t| t.target_name == "chg-api" && t.status == TargetRunStatus::PendingChangeBlocked
        )
    );

    let destructive = Snippet::new(
        "wipe-data".into(),
        "rm -rf /var/lib/data".into(),
        None,
        Vec::new(),
        Vec::new(),
        SnippetRisk::Destructive,
    );
    let destructive_eval =
        evaluate_job_guardrails(&job, run_id, &resolved, Some(&destructive), "staging");
    assert!(destructive_eval.allowed_connections.is_empty());
    assert!(destructive_eval.job_blocked_reason.is_some());

    // Dry run records TriggerKind::DryRun without connecting to 192.0.2.3:22.
    db.add_scheduled_job(&job).expect("insert dry-run job");
    let run = match trigger_job_now(&db, &config, &job, TriggerKind::DryRun, "runner-dry")
        .await
        .expect("trigger dry run")
    {
        TriggerOutcome::Started(run) => run,
        other => panic!("expected Started dry run, got {other:?}"),
    };
    assert_eq!(
        (run.trigger_kind, run.status),
        (TriggerKind::DryRun, RunStatus::Succeeded)
    );
    let targets = db
        .list_schedule_run_targets(run.id)
        .expect("list dry-run targets");
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].status, TargetRunStatus::DryRun);
}

#[test]
fn output_truncation_and_retention_pruning() {
    let (_dir, _config, db) = setup_db();
    let now = Utc::now();

    let mut raw = b"\x1b[31mERROR\x1b[0m:".to_vec();
    raw.extend(std::iter::repeat_n(b'x', MAX_TARGET_OUTPUT_BYTES + 128));
    let (clean, truncated) = cap_and_strip_output(&raw, MAX_TARGET_OUTPUT_BYTES);
    assert!(truncated);
    assert_eq!(clean.len(), MAX_TARGET_OUTPUT_BYTES);
    assert!(!clean.contains("\x1b[") && clean.starts_with("ERROR:"));

    let job = make_job(
        "retention-job",
        None,
        ConcurrencyPolicy::Skip,
        MissedRunPolicy::Skip,
        TargetSelector::WorkspaceLocal,
    );
    db.add_scheduled_job(&job).expect("insert retention job");

    const EXTRA_COMPLETED: usize = 15;
    for i in 0..(MAX_RETENTION_RUNS_PER_JOB + EXTRA_COMPLETED) {
        let run = make_run(
            job.id,
            RunStatus::Succeeded,
            "runner-prune",
            now - Duration::minutes(i as i64),
            None,
        );
        db.insert_schedule_run(&run).expect("insert completed run");
        if i == 0 {
            let target = ScheduleRunTarget {
                id: Uuid::new_v4(),
                run_id: run.id,
                target_name: "host-a".into(),
                connection_id: None,
                status: TargetRunStatus::Succeeded,
                exit_code: Some(0),
                duration_ms: Some(12),
                stdout_text: String::from_utf8_lossy(&raw).into_owned(),
                stderr_text: String::new(),
                truncated: false,
            };
            db.record_schedule_run_target(&target)
                .expect("record target output");
            let stored = db
                .list_schedule_run_targets(run.id)
                .expect("load target output");
            assert_eq!(stored.len(), 1);
            assert!(stored[0].truncated);
            assert_eq!(stored[0].stdout_text.len(), MAX_TARGET_OUTPUT_BYTES);
        }
    }

    let old_ts = now - Duration::days(MAX_RETENTION_DAYS + 10);
    let active_running = make_run(
        job.id,
        RunStatus::Running,
        "runner-live",
        old_ts,
        Some(now + Duration::seconds(60)),
    );
    let active_queued = make_run(job.id, RunStatus::Queued, "runner-live", old_ts, None);
    db.insert_schedule_run(&active_running)
        .expect("insert old running run");
    db.insert_schedule_run(&active_queued)
        .expect("insert old queued run");

    assert_eq!(
        db.prune_schedule_runs(now).expect("prune runs"),
        EXTRA_COMPLETED
    );
    let remaining = db
        .list_schedule_runs(Some(job.id), MAX_RETENTION_RUNS_PER_JOB + 50)
        .expect("list remaining");
    assert_eq!(remaining.len(), MAX_RETENTION_RUNS_PER_JOB + 2);
    assert!(remaining.iter().any(|r| r.id == active_running.id));
    assert!(remaining.iter().any(|r| r.id == active_queued.id));
    assert_eq!(
        remaining
            .iter()
            .filter(|r| r.status == RunStatus::Succeeded)
            .count(),
        MAX_RETENTION_RUNS_PER_JOB
    );
}

#[test]
fn webhook_url_validation_enforces_https_policy() {
    assert!(validate_webhook_url("https://hooks.example.com/notify", false).is_ok());
    assert!(validate_webhook_url("https://hooks.example.com/notify", true).is_ok());
    assert!(validate_webhook_url("http://example.com/hook", false).is_err());
    assert!(validate_webhook_url("http://example.com/hook", true).is_err());
    assert!(validate_webhook_url("http://127.0.0.1:8080/hook", false).is_err());
    assert!(validate_webhook_url("http://127.0.0.1:8080/hook", true).is_ok());
}
