//! Integration and unit tests for `bssh schedule` CLI commands.

use super::*;
use crate::cli::parser::{Cli, Commands};
use crate::models::{
    ActionKind, AiAnalysisMode, ConcurrencyPolicy, Connection, JobAction, MissedRunPolicy,
    RunStatus, ScheduleKind, ScheduleRun, ScheduleRunTarget, ScheduleTimezone, Snippet,
    SnippetParam, SnippetRisk, TargetRunStatus, TargetSelector, TriggerKind, WebhookPreset,
};
use crate::services::ai::synthesis::ErrorDiagnosisResult;
use crate::services::scheduler::notify;
use crate::ui::Style;
use chrono::{Duration, Utc};
use clap::Parser;
use tempfile::tempdir;
use uuid::Uuid;

fn test_config(dir: &std::path::Path) -> AppConfig {
    AppConfig {
        database_path: dir.join("schedule-cli.db"),
        ..Default::default()
    }
}

async fn run_cli(args: &[&str], config: AppConfig) -> Result<()> {
    let cli = Cli::try_parse_from(args)?;
    let Some(Commands::Schedule { command }) = cli.command else {
        panic!("expected Schedule command for {args:?}");
    };
    execute(command, config).await
}

#[tokio::test]
async fn add_list_show_enable_disable_edit_and_remove_lifecycle() {
    let dir = tempdir().unwrap();
    let cfg = test_config(dir.path());
    let db = Database::new(&cfg).unwrap();

    let mut conn = Connection::new("web-1".into(), "10.0.0.10".into(), "ops".into(), 22);
    conn.tags.push("web".into());
    db.add_connection(&conn).unwrap();

    let snip = Snippet::new(
        "disk-check".into(),
        "df -h {{mount}}".into(),
        Some("Check disk".into()),
        vec![SnippetParam {
            name: "mount".into(),
            description: None,
            default: Some("/".into()),
            required: false,
            choices: Vec::new(),
            raw: false,
        }],
        vec!["ops".into()],
        SnippetRisk::Readonly,
    );
    db.add_snippet(&snip).unwrap();

    // Add snippet job with webhook secret
    run_cli(
        &[
            "bssh",
            "schedule",
            "add",
            "nightly-disk",
            "--cron",
            "0 2 * * *",
            "--tz",
            "utc",
            "--snippet",
            "disk-check",
            "-p",
            "mount=/var",
            "--host",
            "web-1",
            "--concurrency",
            "queue",
            "--missed",
            "run_once_on_wake",
            "--timeout",
            "120",
            "--retries",
            "2",
            "--backoff",
            "15",
            "--ai-mode",
            "on_failure",
            "--webhook",
            "http://127.0.0.1:9000/hook",
            "--webhook-preset",
            "slack",
            "--webhook-bearer",
            "secret-tok",
            "--allow-localhost",
            "--description",
            "Disk check",
        ],
        cfg.clone(),
    )
    .await
    .unwrap();

    let job = db.scheduled_job("nightly-disk").unwrap().unwrap();
    assert!(job.enabled);
    assert_eq!(job.schedule_kind, ScheduleKind::Cron);
    assert_eq!(job.timezone, ScheduleTimezone::Utc);
    assert_eq!(job.concurrency_policy, ConcurrencyPolicy::Queue);
    assert_eq!(job.missed_run_policy, MissedRunPolicy::RunOnceOnWake);
    assert_eq!(job.timeout_secs, 120);
    assert_eq!(job.max_retries, 2);
    assert_eq!(job.retry_backoff_secs, 15);
    assert_eq!(job.ai_analysis_mode, AiAnalysisMode::OnFailure);
    assert_eq!(job.notify.preset, WebhookPreset::Slack);
    assert!(job.notify.enabled);
    assert!(job.notify.allow_localhost);
    assert_eq!(
        job.notify.secret_ref.as_deref(),
        Some(notify::webhook_secret_ref(job.id).as_str())
    );
    assert_eq!(job.target, TargetSelector::Hosts(vec![conn.id]));
    assert!(matches!(
        &job.action,
        JobAction::Snippet { snippet_id, params }
            if *snippet_id == snip.id && params.get("mount").map(String::as_str) == Some("/var")
    ));

    // Secret stored outside SQLite
    let (url, bearer) = notify::load_webhook_secret(&cfg, job.id).unwrap();
    assert_eq!(url.as_deref(), Some("http://127.0.0.1:9000/hook"));
    assert_eq!(bearer.as_deref(), Some("secret-tok"));

    // Disable & enable recompute next_run_at
    run_cli(
        &["bssh", "schedule", "disable", "nightly-disk"],
        cfg.clone(),
    )
    .await
    .unwrap();
    let disabled = db.scheduled_job("nightly-disk").unwrap().unwrap();
    assert!(!disabled.enabled);
    assert!(disabled.next_run_at.is_none());

    run_cli(&["bssh", "schedule", "enable", "nightly-disk"], cfg.clone())
        .await
        .unwrap();
    let enabled = db.scheduled_job("nightly-disk").unwrap().unwrap();
    assert!(enabled.enabled);
    assert!(enabled.next_run_at.is_some());

    // Edit job fields and clear webhook
    run_cli(
        &[
            "bssh",
            "schedule",
            "edit",
            "nightly-disk",
            "--preset",
            "every_15m",
            "--cmd",
            "uptime",
            "--tag",
            "web",
            "--allow-prod",
            "true",
            "--retries",
            "3",
            "--clear-webhook",
        ],
        cfg.clone(),
    )
    .await
    .unwrap();
    let edited = db.scheduled_job("nightly-disk").unwrap().unwrap();
    assert_eq!(edited.schedule_kind, ScheduleKind::Preset);
    assert_eq!(edited.schedule_expr, "every_15m");
    assert_eq!(edited.action.kind(), ActionKind::Command);
    assert_eq!(edited.target, TargetSelector::Tag("web".into()));
    assert!(edited.allow_prod);
    assert_eq!(edited.max_retries, 3);
    assert!(!edited.notify.enabled);
    assert!(edited.notify.secret_ref.is_none());
    assert_eq!(
        notify::load_webhook_secret(&cfg, job.id).unwrap(),
        (None, None)
    );

    // List and show (text & json)
    run_cli(&["bssh", "schedule", "list"], cfg.clone())
        .await
        .unwrap();
    run_cli(&["bssh", "schedule", "list", "--json"], cfg.clone())
        .await
        .unwrap();
    run_cli(&["bssh", "schedule", "show", "nightly-disk"], cfg.clone())
        .await
        .unwrap();
    run_cli(
        &["bssh", "schedule", "show", "nightly-disk", "--json"],
        cfg.clone(),
    )
    .await
    .unwrap();

    // Remove cleans up job and webhook secret
    run_cli(
        &[
            "bssh",
            "schedule",
            "edit",
            "nightly-disk",
            "--webhook",
            "https://hooks.example.com/1",
        ],
        cfg.clone(),
    )
    .await
    .unwrap();
    assert!(
        notify::load_webhook_secret(&cfg, job.id)
            .unwrap()
            .0
            .is_some()
    );

    run_cli(&["bssh", "schedule", "remove", "nightly-disk"], cfg.clone())
        .await
        .unwrap();
    assert!(db.scheduled_job("nightly-disk").unwrap().is_none());
    assert_eq!(
        notify::load_webhook_secret(&cfg, job.id).unwrap(),
        (None, None)
    );
}

#[tokio::test]
async fn run_dry_run_tick_history_and_logs_work_end_to_end() {
    let dir = tempdir().unwrap();
    let cfg = test_config(dir.path());
    let db = Database::new(&cfg).unwrap();

    let mut conn = Connection::new("app-1".into(), "10.0.0.20".into(), "ops".into(), 22);
    conn.tags.push("app".into());
    db.add_connection(&conn).unwrap();

    run_cli(
        &[
            "bssh",
            "schedule",
            "add",
            "uptime-check",
            "--at",
            "+30m",
            "--cmd",
            "uptime",
            "--tag",
            "app",
        ],
        cfg.clone(),
    )
    .await
    .unwrap();

    // Dry-run executes immediately and records a terminal DryRun target
    run_cli(
        &["bssh", "schedule", "run", "uptime-check", "--dry-run"],
        cfg.clone(),
    )
    .await
    .unwrap();

    let job = db.scheduled_job("uptime-check").unwrap().unwrap();
    // Manual dry-run must preserve pending one-shot schedule
    assert!(job.enabled);
    assert!(job.next_run_at.is_some());

    let runs = db.list_schedule_runs(Some(job.id), 10).unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].trigger_kind, TriggerKind::DryRun);
    assert_eq!(runs[0].status, RunStatus::Succeeded);

    let targets = db.list_schedule_run_targets(runs[0].id).unwrap();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].status, TargetRunStatus::DryRun);

    // Run history and logs on the recorded run
    run_cli(&["bssh", "schedule", "history"], cfg.clone())
        .await
        .unwrap();
    run_cli(
        &[
            "bssh",
            "schedule",
            "history",
            "uptime-check",
            "--limit",
            "5",
            "--json",
        ],
        cfg.clone(),
    )
    .await
    .unwrap();
    let prefix = runs[0].id.to_string()[..8].to_string();
    run_cli(&["bssh", "schedule", "logs", &prefix], cfg.clone())
        .await
        .unwrap();
    run_cli(
        &["bssh", "schedule", "logs", &prefix, "--json"],
        cfg.clone(),
    )
    .await
    .unwrap();

    // Due backup job via `tick`
    run_cli(
        &[
            "bssh",
            "schedule",
            "add",
            "nightly-backup",
            "--preset",
            "daily_0200",
            "--backup",
            "--keep-last",
            "3",
        ],
        cfg.clone(),
    )
    .await
    .unwrap();
    let mut backup_job = db.scheduled_job("nightly-backup").unwrap().unwrap();
    backup_job.next_run_at = Some(Utc::now() - Duration::seconds(10));
    db.update_scheduled_job(&backup_job).unwrap();

    run_cli(&["bssh", "schedule", "tick"], cfg.clone())
        .await
        .unwrap();
    let backup_runs = db.list_schedule_runs(Some(backup_job.id), 5).unwrap();
    assert_eq!(backup_runs.len(), 1);
    assert_eq!(backup_runs[0].status, RunStatus::Succeeded);
}

#[test]
fn add_rejects_local_target_for_ssh_commands_and_render_logs_shows_ai_diagnosis() {
    let dir = tempdir().unwrap();
    let cfg = test_config(dir.path());
    let db = Database::new(&cfg).unwrap();

    let cli = Cli::try_parse_from([
        "bssh",
        "schedule",
        "add",
        "bad-local",
        "--preset",
        "hourly",
        "--cmd",
        "uptime",
        "--local",
    ])
    .unwrap();
    let Some(Commands::Schedule {
        command: ScheduleCommands::Add(args),
    }) = cli.command
    else {
        panic!("expected Add");
    };
    let err = crud::execute_add(&db, &cfg, *args).unwrap_err();
    assert!(err.to_string().contains("require --host"));

    let now = Utc::now();
    let run = ScheduleRun {
        id: Uuid::new_v4(),
        job_id: Uuid::new_v4(),
        trigger_kind: TriggerKind::Scheduled,
        status: RunStatus::Failed,
        attempt: 1,
        runner_id: "host:1:uuid".into(),
        lease_expires_at: None,
        started_at: now,
        finished_at: Some(now),
        duration_ms: Some(1250),
        summary: "0/1 succeeded".into(),
        ai_diagnosis: Some(ErrorDiagnosisResult {
            root_cause: "Port already in use".into(),
            explanation: "Listener already bound".into(),
            suggested_fix: Some("ss -tulpn".into()),
            risk_level: "medium".into(),
            redactions_applied: 1,
            used_llm: false,
        }),
        error_message: Some("exit code 1".into()),
    };
    let targets = vec![ScheduleRunTarget {
        id: Uuid::new_v4(),
        run_id: run.id,
        target_name: "web-1".into(),
        connection_id: None,
        status: TargetRunStatus::Failed,
        exit_code: Some(1),
        duration_ms: Some(1250),
        stdout_text: "checking".into(),
        stderr_text: "address already in use".into(),
        truncated: false,
    }];
    let rendered = format_runs::render_logs(None, &run, &targets, &Style::plain());
    assert!(rendered.contains("Port already in use"));
    assert!(rendered.contains("address already in use"));
    assert!(rendered.contains("ss -tulpn"));
}
