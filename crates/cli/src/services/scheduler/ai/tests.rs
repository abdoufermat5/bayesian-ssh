use super::*;
use crate::models::{
    ConcurrencyPolicy, MissedRunPolicy, NotifyPolicy, ScheduleKind, ScheduleTimezone,
    TargetSelector, TriggerKind,
};
use crate::services::ai::synthesis::LlmBackend;
use std::path::PathBuf;
use tempfile::tempdir;

fn mk_job(mode: AiAnalysisMode) -> ScheduledJob {
    let now = Utc::now();
    ScheduledJob {
        id: Uuid::new_v4(),
        name: "nightly-check".into(),
        description: String::new(),
        enabled: true,
        schedule_kind: ScheduleKind::Cron,
        schedule_expr: "0 * * * *".into(),
        timezone: ScheduleTimezone::Utc,
        next_run_at: Some(now),
        last_run_at: None,
        action: JobAction::Command {
            command: "systemctl restart app".into(),
            shell: None,
        },
        target: TargetSelector::AllHosts,
        allow_prod: false,
        allow_destructive: false,
        concurrency_policy: ConcurrencyPolicy::Skip,
        missed_run_policy: MissedRunPolicy::Skip,
        timeout_secs: 60,
        max_retries: 0,
        retry_backoff_secs: 10,
        ai_analysis_mode: mode,
        notify: NotifyPolicy::default(),
        created_at: now,
        updated_at: now,
    }
}

fn mk_run(job_id: Uuid, status: RunStatus, err: Option<&str>) -> ScheduleRun {
    let now = Utc::now();
    ScheduleRun {
        id: Uuid::new_v4(),
        job_id,
        trigger_kind: TriggerKind::Scheduled,
        status,
        attempt: 1,
        runner_id: "r1".into(),
        lease_expires_at: None,
        started_at: now,
        finished_at: Some(now),
        duration_ms: Some(120),
        summary: "run completed".into(),
        ai_diagnosis: None,
        error_message: err.map(str::to_string),
    }
}

fn mk_tgt(
    run_id: Uuid,
    name: &str,
    status: TargetRunStatus,
    exit: Option<i32>,
    stderr: &str,
) -> ScheduleRunTarget {
    ScheduleRunTarget {
        id: Uuid::new_v4(),
        run_id,
        target_name: name.into(),
        connection_id: Some(Uuid::new_v4()),
        status,
        exit_code: exit,
        duration_ms: Some(50),
        stdout_text: String::new(),
        stderr_text: stderr.into(),
        truncated: false,
    }
}

#[tokio::test]
async fn post_mortem_modes_redaction_and_llm_fallback() {
    let mut cfg = AppConfig::default();
    let failed = mk_run(Uuid::new_v4(), RunStatus::Failed, None);
    assert!(
        analyze_run_post_mortem(&mk_job(AiAnalysisMode::Off), &failed, &[], &cfg, &[])
            .await
            .is_none()
    );

    let ok_run = mk_run(Uuid::new_v4(), RunStatus::Succeeded, None);
    assert!(
        analyze_run_post_mortem(&mk_job(AiAnalysisMode::OnFailure), &ok_run, &[], &cfg, &[])
            .await
            .is_none()
    );

    let tgt = mk_tgt(
        failed.id,
        "web-1",
        TargetRunStatus::Failed,
        Some(1),
        "No space left on device",
    );
    let diag = analyze_run_post_mortem(
        &mk_job(AiAnalysisMode::OnFailure),
        &failed,
        &[tgt],
        &cfg,
        &[],
    )
    .await
    .unwrap();
    assert_eq!(diag.root_cause, "Disk full");

    let ok_tgt = mk_tgt(ok_run.id, "web-1", TargetRunStatus::Succeeded, Some(0), "");
    assert!(
        analyze_run_post_mortem(
            &mk_job(AiAnalysisMode::Always),
            &ok_run,
            &[ok_tgt],
            &cfg,
            &[]
        )
        .await
        .is_some()
    );

    cfg.ai.llm_backend = Some(LlmBackend::LocalMcp {
        socket_path: PathBuf::from("/nonexistent/bssh.sock"),
    });
    let run = mk_run(Uuid::new_v4(), RunStatus::TimedOut, None);
    let msg = format!(
        "{}\nAuthorization: Bearer super_secret_bearer_token_1234567890\nPASSWORD=myVaultPassword!99\nPermission denied",
        "x".repeat(20_000)
    );
    let noisy = mk_tgt(run.id, "db-1", TargetRunStatus::TimedOut, Some(124), &msg);
    let job = mk_job(AiAnalysisMode::OnFailure);
    assert!(
        build_post_mortem_context(&job, &run, std::slice::from_ref(&noisy))
            .0
            .len()
            <= MAX_CONTEXT_BYTES
    );

    let diag = analyze_run_post_mortem(&job, &run, &[noisy], &cfg, &["myVaultPassword!99".into()])
        .await
        .unwrap();
    assert_eq!(diag.root_cause, "Permission denied");
    assert!(diag.redactions_applied >= 2);
    assert!(
        !diag
            .explanation
            .contains("super_secret_bearer_token_1234567890")
    );
    assert!(!diag.explanation.contains("myVaultPassword!99"));
}

#[tokio::test]
async fn generate_ai_summary_collects_runs_pqc_and_redacts_tokens() {
    let dir = tempdir().unwrap();
    let mut cfg = AppConfig {
        database_path: dir.path().join("ai_summary.db"),
        ..Default::default()
    };
    cfg.ai.llm_backend = Some(LlmBackend::LocalMcp {
        socket_path: dir.path().join("missing.sock"),
    });
    let db = Database::new(&cfg).unwrap();

    let job = mk_job(AiAnalysisMode::OnFailure);
    db.add_scheduled_job(&job).unwrap();
    let run = mk_run(
        job.id,
        RunStatus::Failed,
        Some("API_TOKEN=ghp_1234567890abcdef1234567890abcdef1234"),
    );
    db.insert_schedule_run(&run).unwrap();
    db.record_schedule_run_target(&mk_tgt(
        run.id,
        "app-1",
        TargetRunStatus::Failed,
        Some(1),
        "Connection refused while reaching postgres://user:topSecretPw@db:5432/app",
    ))
    .unwrap();

    let (summary, diag) = generate_ai_summary(&db, &cfg, 24, true, true, true)
        .await
        .unwrap();
    assert!(summary.contains("Jobs: 1 total (1 enabled, 0 disabled)"));
    assert!(summary.contains("Host & Security Posture:"));
    assert!(
        !summary.contains("ghp_1234567890abcdef1234567890abcdef1234")
            && !summary.contains("topSecretPw")
    );
    let diag = diag.expect("failed run produces offline diagnosis");
    assert_eq!(diag.root_cause, "Connection refused");
    assert!(diag.redactions_applied >= 2);

    let (minimal, no_diag) = generate_ai_summary(&db, &cfg, 24, false, false, false)
        .await
        .unwrap();
    assert!(!minimal.contains("Host & Security Posture:") && no_diag.is_none());
}
