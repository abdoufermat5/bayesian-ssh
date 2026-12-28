use super::super::*;
use clap::Parser;

#[test]
fn snippet_commands_parse() {
    let cli = Cli::try_parse_from([
        "bssh",
        "snippet",
        "add",
        "tail-logs",
        "journalctl -u {{service}} -n {{lines}}",
        "--description",
        "Tail logs",
        "--tag",
        "ops,logs",
        "--risk",
        "mutating",
        "--param",
        "lines:100",
        "--param",
        "service",
    ])
    .unwrap();
    match cli.command {
        Some(Commands::Snippet {
            command:
                SnippetCommands::Add {
                    name,
                    body,
                    description,
                    tag,
                    risk,
                    param,
                },
        }) => {
            assert_eq!(name, "tail-logs");
            assert_eq!(body, vec!["journalctl -u {{service}} -n {{lines}}"]);
            assert_eq!(description.as_deref(), Some("Tail logs"));
            assert_eq!(tag, vec!["ops", "logs"]);
            assert_eq!(risk, crate::models::SnippetRisk::Mutating);
            assert_eq!(param, vec!["lines:100", "service"]);
        }
        _ => panic!("expected `snippet add`"),
    }

    assert!(
        Cli::try_parse_from([
            "bssh", "snippet", "add", "bad-risk", "uptime", "--risk", "unknown"
        ])
        .is_err()
    );

    assert!(
        Cli::try_parse_from([
            "bssh", "snippet", "list", "--tag", "ops", "--query", "nginx", "--json"
        ])
        .is_ok()
    );
    assert!(Cli::try_parse_from(["bssh", "snippet", "show", "tail-logs", "--json"]).is_ok());
    assert!(
        Cli::try_parse_from([
            "bssh",
            "snippet",
            "edit",
            "tail-logs",
            "--body",
            "uptime",
            "--description",
            "Check uptime",
            "--risk",
            "readonly",
            "--tag",
            "ops"
        ])
        .is_ok()
    );
    assert!(Cli::try_parse_from(["bssh", "snippet", "remove", "tail-logs"]).is_ok());

    let run_cli = Cli::try_parse_from([
        "bssh",
        "snippet",
        "run",
        "tail-logs",
        "-t",
        "prod",
        "-p",
        "service=nginx",
        "-p",
        "lines=50",
        "--dry-run",
        "--yes",
    ])
    .unwrap();
    match run_cli.command {
        Some(Commands::Snippet {
            command:
                SnippetCommands::Run {
                    name,
                    target,
                    tag,
                    all,
                    param,
                    dry_run,
                    yes,
                    ..
                },
        }) => {
            assert_eq!(name, "tail-logs");
            assert_eq!(target, None);
            assert_eq!(tag.as_deref(), Some("prod"));
            assert!(!all);
            assert_eq!(param, vec!["service=nginx", "lines=50"]);
            assert!(dry_run);
            assert!(yes);
        }
        _ => panic!("expected `snippet run`"),
    }

    // Target host and --tag are mutually exclusive.
    assert!(
        Cli::try_parse_from(["bssh", "snippet", "run", "tail-logs", "web-1", "-t", "prod"])
            .is_err()
    );
    assert!(Cli::try_parse_from(["bssh", "snippet", "export", "-o", "out.json"]).is_ok());
    assert!(Cli::try_parse_from(["bssh", "snippet", "import", "out.json", "--overwrite"]).is_ok());
}

#[test]
fn credentials_unlock_and_lock_parse() {
    let unlock = Cli::try_parse_from(["bssh", "credentials", "unlock"]).unwrap();
    match unlock.command {
        Some(Commands::Credentials {
            command: CredentialsCommands::Unlock,
        }) => {}
        _ => panic!("expected `credentials unlock`"),
    }

    let lock = Cli::try_parse_from(["bssh", "credentials", "lock"]).unwrap();
    match lock.command {
        Some(Commands::Credentials {
            command: CredentialsCommands::Lock,
        }) => {}
        _ => panic!("expected `credentials lock`"),
    }
}

#[test]
fn schedule_subcommands_parse_and_validate_groups() {
    use crate::models::{
        AiAnalysisMode, ConcurrencyPolicy, MissedRunPolicy, SchedulePreset, ScheduleTimezone,
        WebhookPreset,
    };

    assert!(Cli::try_parse_from(["bssh", "schedule", "list", "--json"]).is_ok());
    assert!(Cli::try_parse_from(["bssh", "schedule", "show", "nightly", "--json"]).is_ok());
    assert!(Cli::try_parse_from(["bssh", "schedule", "enable", "nightly"]).is_ok());
    assert!(Cli::try_parse_from(["bssh", "schedule", "disable", "nightly"]).is_ok());
    assert!(Cli::try_parse_from(["bssh", "schedule", "remove", "nightly"]).is_ok());
    assert!(Cli::try_parse_from(["bssh", "schedule", "run", "nightly", "--dry-run"]).is_ok());
    assert!(
        Cli::try_parse_from([
            "bssh", "schedule", "history", "nightly", "--limit", "5", "--json"
        ])
        .is_ok()
    );
    assert!(Cli::try_parse_from(["bssh", "schedule", "logs", "deadbeef", "--json"]).is_ok());
    assert!(Cli::try_parse_from(["bssh", "schedule", "tick"]).is_ok());
    assert!(Cli::try_parse_from(["bssh", "schedule", "daemon", "--interval", "10"]).is_ok());
    assert!(Cli::try_parse_from(["bssh", "schedule", "install-timer", "--uninstall"]).is_ok());

    let cli = Cli::try_parse_from([
        "bssh",
        "schedule",
        "add",
        "nightly-audit",
        "--preset",
        "daily-0200",
        "--tz",
        "utc",
        "--pqc-audit",
        "--fail-on-classical",
        "--include-local-audit",
        "--host",
        "web-1",
        "--host",
        "web-2,db-1",
        "--allow-prod",
        "--allow-destructive",
        "--concurrency",
        "cancel-previous",
        "--missed",
        "run-once-on-wake",
        "--timeout",
        "90",
        "--retries",
        "2",
        "--backoff",
        "10",
        "--ai-mode",
        "on-failure",
        "--webhook",
        "https://hooks.example.com/1",
        "--webhook-preset",
        "discord",
        "--webhook-bearer",
        "tok",
        "--allow-localhost",
        "--disabled",
        "--description",
        "Nightly audit",
    ])
    .unwrap();

    match cli.command {
        Some(Commands::Schedule {
            command: ScheduleCommands::Add(args),
        }) => {
            assert_eq!(args.name, "nightly-audit");
            assert_eq!(args.preset, Some(SchedulePreset::Daily0200));
            assert_eq!(args.tz, ScheduleTimezone::Utc);
            assert!(args.pqc_audit);
            assert!(args.fail_on_classical);
            assert!(args.include_local_audit);
            assert_eq!(args.host, vec!["web-1", "web-2", "db-1"]);
            assert!(args.allow_prod);
            assert!(args.allow_destructive);
            assert_eq!(args.concurrency, ConcurrencyPolicy::CancelPrevious);
            assert_eq!(args.missed, MissedRunPolicy::RunOnceOnWake);
            assert_eq!(args.timeout, 90);
            assert_eq!(args.retries, 2);
            assert_eq!(args.backoff, 10);
            assert_eq!(args.ai_mode, AiAnalysisMode::OnFailure);
            assert_eq!(args.webhook.as_deref(), Some("https://hooks.example.com/1"));
            assert_eq!(args.webhook_preset, WebhookPreset::Discord);
            assert_eq!(args.webhook_bearer.as_deref(), Some("tok"));
            assert!(args.allow_localhost);
            assert!(args.disabled);
            assert_eq!(args.description, "Nightly audit");
        }
        _ => panic!("expected `schedule add`"),
    }

    // All 7 action variants + schedule/target combinations
    assert!(
        Cli::try_parse_from([
            "bssh",
            "schedule",
            "add",
            "j1",
            "--cron",
            "0 * * * *",
            "--snippet",
            "disk",
            "-p",
            "mount=/",
            "--tag",
            "ops"
        ])
        .is_ok()
    );
    assert!(
        Cli::try_parse_from([
            "bssh", "schedule", "add", "j2", "--at", "+30m", "--cmd", "uptime", "--group", "aws"
        ])
        .is_ok()
    );
    assert!(
        Cli::try_parse_from([
            "bssh", "schedule", "add", "j3", "--preset", "hourly", "--sync", "--local"
        ])
        .is_ok()
    );
    assert!(
        Cli::try_parse_from([
            "bssh",
            "schedule",
            "add",
            "j4",
            "--preset",
            "every_5m",
            "--tunnel-health",
            "--auto-restart"
        ])
        .is_ok()
    );
    assert!(
        Cli::try_parse_from([
            "bssh",
            "schedule",
            "add",
            "j5",
            "--preset",
            "@daily",
            "--ai-summary",
            "--lookback-hours",
            "12",
            "--use-llm"
        ])
        .is_ok()
    );

    // Reject missing or conflicting groups and out-of-range numeric bounds
    assert!(Cli::try_parse_from(["bssh", "schedule", "add", "bad", "--backup"]).is_err());
    assert!(
        Cli::try_parse_from([
            "bssh",
            "schedule",
            "add",
            "bad",
            "--preset",
            "hourly",
            "--cron",
            "0 * * * *",
            "--backup"
        ])
        .is_err()
    );
    assert!(
        Cli::try_parse_from([
            "bssh", "schedule", "add", "bad", "--preset", "hourly", "--sync", "--backup"
        ])
        .is_err()
    );
    assert!(
        Cli::try_parse_from([
            "bssh", "schedule", "add", "bad", "--preset", "hourly", "--cmd", "ls", "--all",
            "--local"
        ])
        .is_err()
    );
    assert!(
        Cli::try_parse_from([
            "bssh",
            "schedule",
            "add",
            "bad",
            "--preset",
            "hourly",
            "--backup",
            "--webhook-bearer",
            "secret"
        ])
        .is_err()
    );
    assert!(
        Cli::try_parse_from([
            "bssh",
            "schedule",
            "add",
            "bad",
            "--preset",
            "hourly",
            "--backup",
            "--timeout",
            "0"
        ])
        .is_err()
    );
    assert!(Cli::try_parse_from(["bssh", "schedule", "history", "--limit", "0"]).is_err());
    assert!(Cli::try_parse_from(["bssh", "schedule", "daemon", "--interval", "0"]).is_err());
    assert!(
        Cli::try_parse_from([
            "bssh",
            "schedule",
            "edit",
            "nightly",
            "--webhook",
            "https://x",
            "--clear-webhook"
        ])
        .is_err()
    );
}
