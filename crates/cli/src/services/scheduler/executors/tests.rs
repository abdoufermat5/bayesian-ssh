use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use chrono::Utc;
use tempfile::TempDir;
use tokio::sync::watch;
use uuid::Uuid;

use super::execute_job_run;
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::{
    AiAnalysisMode, ConcurrencyPolicy, Connection, JobAction, MissedRunPolicy, NotifyPolicy,
    RunStatus, ScheduleKind, ScheduleTimezone, ScheduledJob, Snippet, SnippetRisk, TargetRunStatus,
    TargetSelector,
};
use crate::services::crypto::decrypt_data;
use crate::services::inventory::secrets::SourceSecretStore;

fn test_db() -> (TempDir, AppConfig, Database) {
    let dir = TempDir::new().unwrap();
    let mut cfg = AppConfig::default_for_env("staging");
    cfg.database_path = dir.path().join("history.db");
    let db = Database::new(&cfg).unwrap();
    (dir, cfg, db)
}

fn make_job(action: JobAction, target: TargetSelector) -> ScheduledJob {
    let now = Utc::now();
    ScheduledJob {
        id: Uuid::new_v4(),
        name: "test-job".to_string(),
        description: String::new(),
        enabled: true,
        schedule_kind: ScheduleKind::Cron,
        schedule_expr: "*/5 * * * *".to_string(),
        timezone: ScheduleTimezone::Utc,
        next_run_at: Some(now),
        last_run_at: None,
        action,
        target,
        allow_prod: false,
        allow_destructive: false,
        concurrency_policy: ConcurrencyPolicy::Skip,
        missed_run_policy: MissedRunPolicy::Skip,
        timeout_secs: 30,
        max_retries: 0,
        retry_backoff_secs: 0,
        ai_analysis_mode: AiAnalysisMode::Off,
        notify: NotifyPolicy::default(),
        created_at: now,
        updated_at: now,
    }
}

#[tokio::test]
async fn cancel_watch_aborts_immediately() {
    let (_dir, cfg, db) = test_db();
    let job = make_job(
        JobAction::AiSummary {
            lookback_hours: 24,
            include_pqc: false,
            include_failed_runs: true,
            use_llm: false,
        },
        TargetSelector::WorkspaceLocal,
    );
    let (_tx, rx) = watch::channel(true);
    let out = execute_job_run(&db, &cfg, &job, Uuid::new_v4(), false, rx).await;
    assert_eq!(out.status, RunStatus::Cancelled);
}

#[tokio::test]
async fn snippet_destructive_guardrail_and_dry_run_command() {
    let (_dir, cfg, db) = test_db();
    let mut c1 = Connection::new("app-1".into(), "10.0.0.1".into(), "ops".into(), 22);
    c1.tags.push("web".into());
    db.add_connection(&c1).unwrap();
    let mut c_prod = Connection::new("db-prod".into(), "10.0.0.2".into(), "ops".into(), 22);
    c_prod.tags.push("web".into());
    c_prod.tags.push("prod".into());
    db.add_connection(&c_prod).unwrap();

    let snip = Snippet::new(
        "nuke".into(),
        "rm -rf /tmp/x".into(),
        None,
        vec![],
        vec![],
        SnippetRisk::Destructive,
    );
    db.add_snippet(&snip).unwrap();

    let job = make_job(
        JobAction::Snippet {
            snippet_id: snip.id,
            params: HashMap::new(),
        },
        TargetSelector::Tag("web".into()),
    );
    let (_tx, rx) = watch::channel(false);
    let blocked = execute_job_run(&db, &cfg, &job, Uuid::new_v4(), false, rx.clone()).await;
    assert_eq!(blocked.status, RunStatus::BlockedGuardrail);

    let cmd_job = make_job(
        JobAction::Command {
            command: "echo 'hi'".into(),
            shell: Some("/bin/sh".into()),
        },
        TargetSelector::Tag("web".into()),
    );
    let dry = execute_job_run(&db, &cfg, &cmd_job, Uuid::new_v4(), true, rx).await;
    assert_eq!(dry.status, RunStatus::Succeeded);
    assert_eq!(dry.targets.len(), 2);
    assert!(
        dry.targets
            .iter()
            .any(|t| t.status == TargetRunStatus::DryRun
                && t.stdout_text == "'/bin/sh' -c 'echo '\\''hi'\\'''")
    );
    assert!(
        dry.targets
            .iter()
            .any(|t| t.status == TargetRunStatus::ProdBlocked)
    );
}

#[tokio::test]
async fn vault_backup_encrypts_rotates_and_requires_passphrase() {
    let (dir, cfg, db) = test_db();
    let out_dir = dir.path().join("backups");
    let mut job = make_job(
        JobAction::VaultBackup {
            output_dir: Some(out_dir.clone()),
            keep_last: 2,
            encrypt_export: true,
        },
        TargetSelector::WorkspaceLocal,
    );
    let (_tx, rx) = watch::channel(false);

    // Without passphrase in secret store or env, encrypted backup fails explicitly.
    let fail = execute_job_run(&db, &cfg, &job, Uuid::new_v4(), false, rx.clone()).await;
    assert_eq!(fail.status, RunStatus::Failed);
    assert!(!out_dir.exists() || fs::read_dir(&out_dir).unwrap().count() == 0);

    // Store passphrase in SourceSecretStore and produce 3 backups keeping last 2.
    let store = SourceSecretStore::for_config(&cfg);
    store
        .set(job.id, "backup_passphrase", "secret-pass-123")
        .unwrap();
    for _ in 0..3 {
        let ok = execute_job_run(&db, &cfg, &job, Uuid::new_v4(), false, rx.clone()).await;
        assert_eq!(ok.status, RunStatus::Succeeded, "{:?}", ok.error_message);
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    let files: Vec<PathBuf> = fs::read_dir(&out_dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    assert_eq!(files.len(), 2);
    for path in &files {
        assert!(path.to_string_lossy().ends_with(".db.enc"));
        let bytes = fs::read(path).unwrap();
        let plain = decrypt_data(&bytes, "secret-pass-123").unwrap();
        assert!(plain.starts_with(b"SQLite format 3\0"));
    }

    // Dry-run does not create extra files.
    job.action = JobAction::VaultBackup {
        output_dir: Some(out_dir.clone()),
        keep_last: 1,
        encrypt_export: false,
    };
    let dry = execute_job_run(&db, &cfg, &job, Uuid::new_v4(), true, rx).await;
    assert_eq!(dry.status, RunStatus::Succeeded);
    assert_eq!(dry.targets[0].status, TargetRunStatus::DryRun);
}

#[tokio::test]
async fn ai_summary_and_missing_tunnel_outcomes() {
    let (_dir, cfg, db) = test_db();
    let (_tx, rx) = watch::channel(false);

    let ai_job = make_job(
        JobAction::AiSummary {
            lookback_hours: 12,
            include_pqc: true,
            include_failed_runs: true,
            use_llm: false,
        },
        TargetSelector::WorkspaceLocal,
    );
    let ok = execute_job_run(&db, &cfg, &ai_job, Uuid::new_v4(), false, rx.clone()).await;
    assert_eq!(ok.status, RunStatus::Succeeded);
    assert_eq!(ok.targets[0].status, TargetRunStatus::Succeeded);

    let tun_job = make_job(
        JobAction::TunnelHealth {
            tunnel_ids: vec![Uuid::new_v4()],
            auto_restart: false,
        },
        TargetSelector::WorkspaceLocal,
    );
    let tun_fail = execute_job_run(&db, &cfg, &tun_job, Uuid::new_v4(), false, rx).await;
    assert_eq!(tun_fail.status, RunStatus::Failed);
    assert_eq!(tun_fail.targets[0].status, TargetRunStatus::Failed);
}
