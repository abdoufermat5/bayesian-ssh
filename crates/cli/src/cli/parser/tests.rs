use super::*;
use clap::Parser;

#[test]
fn teams_device_revoke_parses() {
    let id = "6f1c2f64-2a63-4a43-9a43-1f0f0b6f6c11";
    let cli = Cli::try_parse_from(["bssh", "teams", "device", "revoke", id]).unwrap();
    match cli.command {
        Some(Commands::Teams {
            command:
                TeamsCommands::Device {
                    command: TeamsDeviceCommands::Revoke { device_id },
                },
        }) => assert_eq!(device_id.to_string(), id),
        _ => panic!("expected `teams device revoke`"),
    }
    assert!(Cli::try_parse_from(["bssh", "teams", "device", "revoke"]).is_err());
    assert!(Cli::try_parse_from(["bssh", "teams", "device", "revoke", "nope"]).is_err());
}

#[test]
fn teams_audit_limit_and_all_exclude_each_other() {
    assert!(Cli::try_parse_from(["bssh", "teams", "audit", "t", "--limit", "500"]).is_ok());
    assert!(Cli::try_parse_from(["bssh", "teams", "audit", "t", "--all"]).is_ok());
    assert!(Cli::try_parse_from(["bssh", "teams", "audit", "t", "--all", "--limit", "5"]).is_err());
}

#[test]
fn org_commands_parse() {
    assert!(Cli::try_parse_from(["bssh", "org", "list"]).is_ok());
    assert!(Cli::try_parse_from(["bssh", "org", "show"]).is_ok());
    assert!(Cli::try_parse_from(["bssh", "org", "show", "platform"]).is_ok());
    assert!(Cli::try_parse_from(["bssh", "org", "create"]).is_ok());
    assert!(
        Cli::try_parse_from(["bssh", "org", "owners", "add", "platform", "bo@example.com"]).is_ok()
    );
    assert!(
        Cli::try_parse_from([
            "bssh",
            "org",
            "owners",
            "remove",
            "platform",
            "bo@example.com"
        ])
        .is_ok()
    );
    assert!(Cli::try_parse_from(["bssh", "teams", "create", "infra", "--org", "platform"]).is_ok());

    let cli =
        Cli::try_parse_from(["bssh", "org", "billing", "--checkout", "--seats", "8"]).unwrap();
    match cli.command {
        Some(Commands::Org {
            command:
                OrgCommands::Billing {
                    org,
                    checkout,
                    seats,
                    yearly,
                    manage,
                },
        }) => {
            assert_eq!(org, None);
            assert!(checkout);
            assert_eq!(seats, Some(8));
            assert!(!yearly);
            assert!(!manage);
        }
        _ => panic!("expected `org billing`"),
    }
    // `--manage` and `--checkout` are alternatives, and seats need checkout.
    assert!(Cli::try_parse_from(["bssh", "org", "billing", "--manage", "--checkout"]).is_err());
    assert!(Cli::try_parse_from(["bssh", "org", "billing", "--seats", "4"]).is_err());
}

#[test]
fn connect_without_port_keeps_stored_port() {
    // A clap default here would silently override the saved port.
    let cli = Cli::try_parse_from(["bssh", "connect", "db01"]).unwrap();
    match cli.command {
        Some(Commands::Connect { port, .. }) => assert_eq!(port, None),
        _ => unreachable!(),
    }
}

#[test]
fn port_zero_rejected() {
    assert!(Cli::try_parse_from(["bssh", "connect", "db01", "-p", "0"]).is_err());
    assert!(Cli::try_parse_from(["bssh", "add", "n", "h", "-p", "0"]).is_err());
}

#[test]
fn teams_init_accepts_email_code() {
    let cli = Cli::try_parse_from([
        "bssh",
        "teams",
        "init",
        "--server",
        "https://teams.example.com",
        "--email",
        "ana@example.com",
        "--email-code",
        "123456",
    ])
    .unwrap();
    match cli.command {
        Some(Commands::Teams {
            command:
                TeamsCommands::Init {
                    server,
                    email,
                    email_code,
                    ..
                },
        }) => {
            assert_eq!(server, "https://teams.example.com");
            assert_eq!(email, "ana@example.com");
            assert_eq!(email_code.as_deref(), Some("123456"));
        }
        _ => unreachable!(),
    }
    // Optional: setup without a code still parses.
    let cli = Cli::try_parse_from([
        "bssh",
        "teams",
        "init",
        "--server",
        "https://teams.example.com",
        "--email",
        "ana@example.com",
    ])
    .unwrap();
    match cli.command {
        Some(Commands::Teams {
            command: TeamsCommands::Init { email_code, .. },
        }) => assert_eq!(email_code, None),
        _ => unreachable!(),
    }
}

#[test]
fn forward_agent_flags_parse() {
    let cli = Cli::try_parse_from(["bssh", "add", "n", "h", "--forward-agent"]).unwrap();
    match cli.command {
        Some(Commands::Add {
            forward_agent,
            no_forward_agent,
            ..
        }) => {
            assert!(forward_agent);
            assert!(!no_forward_agent);
        }
        _ => panic!("expected `add`"),
    }

    let cli = Cli::try_parse_from(["bssh", "edit", "n", "--no-forward-agent"]).unwrap();
    match cli.command {
        Some(Commands::Edit {
            forward_agent,
            no_forward_agent,
            ..
        }) => {
            assert!(!forward_agent);
            assert!(no_forward_agent);
        }
        _ => panic!("expected `edit`"),
    }

    assert!(
        Cli::try_parse_from([
            "bssh",
            "add",
            "n",
            "h",
            "--forward-agent",
            "--no-forward-agent"
        ])
        .is_err()
    );
    assert!(Cli::try_parse_from(["bssh", "confirm", "db-prod"]).is_ok());
}

#[test]
fn forward_local_and_remote_parse_and_exclude_each_other() {
    let cli =
        Cli::try_parse_from(["bssh", "forward", "db01", "-L", "5432:localhost:5432"]).unwrap();
    match cli.command {
        Some(Commands::Forward {
            target,
            local,
            remote,
        }) => {
            assert_eq!(target, "db01");
            assert_eq!(local.as_deref(), Some("5432:localhost:5432"));
            assert_eq!(remote, None);
        }
        _ => panic!("expected `forward -L`"),
    }

    let cli =
        Cli::try_parse_from(["bssh", "forward", "app01", "-R", "8080:127.0.0.1:3000"]).unwrap();
    match cli.command {
        Some(Commands::Forward {
            target,
            local,
            remote,
        }) => {
            assert_eq!(target, "app01");
            assert_eq!(local, None);
            assert_eq!(remote.as_deref(), Some("8080:127.0.0.1:3000"));
        }
        _ => panic!("expected `forward -R`"),
    }

    // Mutually exclusive, and at least one is required.
    assert!(
        Cli::try_parse_from([
            "bssh",
            "forward",
            "db01",
            "-L",
            "5432:localhost:5432",
            "-R",
            "8080:127.0.0.1:3000"
        ])
        .is_err()
    );
    assert!(Cli::try_parse_from(["bssh", "forward", "db01"]).is_err());
}

#[test]
fn tunnel_subcommands_parse() {
    let cli = Cli::try_parse_from([
        "bssh",
        "tunnel",
        "add",
        "pg",
        "db01",
        "-L",
        "5432:localhost:5432",
        "--auto-reconnect",
        "--description",
        "Prod Postgres",
    ])
    .unwrap();
    match cli.command {
        Some(Commands::Tunnel {
            command:
                TunnelCommands::Add {
                    name,
                    host,
                    local,
                    remote,
                    dynamic,
                    auto_reconnect,
                    description,
                },
        }) => {
            assert_eq!(name, "pg");
            assert_eq!(host, "db01");
            assert_eq!(local.as_deref(), Some("5432:localhost:5432"));
            assert_eq!(remote, None);
            assert_eq!(dynamic, None);
            assert!(auto_reconnect);
            assert_eq!(description.as_deref(), Some("Prod Postgres"));
        }
        _ => panic!("expected `tunnel add -L`"),
    }

    let cli = Cli::try_parse_from([
        "bssh",
        "tunnel",
        "add",
        "hook",
        "app01",
        "-R",
        "0.0.0.0:8080:127.0.0.1:3000",
    ])
    .unwrap();
    match cli.command {
        Some(Commands::Tunnel {
            command:
                TunnelCommands::Add {
                    name,
                    host,
                    local,
                    remote,
                    dynamic,
                    auto_reconnect,
                    description,
                },
        }) => {
            assert_eq!(name, "hook");
            assert_eq!(host, "app01");
            assert_eq!(local, None);
            assert_eq!(remote.as_deref(), Some("0.0.0.0:8080:127.0.0.1:3000"));
            assert_eq!(dynamic, None);
            assert!(!auto_reconnect);
            assert_eq!(description, None);
        }
        _ => panic!("expected `tunnel add -R`"),
    }

    let cli = Cli::try_parse_from([
        "bssh",
        "tunnel",
        "add",
        "socks",
        "bastion",
        "-D",
        "[::1]:1080",
    ])
    .unwrap();
    match cli.command {
        Some(Commands::Tunnel {
            command: TunnelCommands::Add { dynamic, .. },
        }) => assert_eq!(dynamic.as_deref(), Some("[::1]:1080")),
        _ => panic!("expected `tunnel add -D`"),
    }

    // Exactly one of -L / -R / -D is required.
    assert!(Cli::try_parse_from(["bssh", "tunnel", "add", "bad", "db01"]).is_err());
    assert!(
        Cli::try_parse_from([
            "bssh",
            "tunnel",
            "add",
            "bad",
            "db01",
            "-L",
            "5432:localhost:5432",
            "-R",
            "8080:127.0.0.1:3000"
        ])
        .is_err()
    );
    assert!(
        Cli::try_parse_from([
            "bssh",
            "tunnel",
            "add",
            "bad",
            "db01",
            "-L",
            "5432:localhost:5432",
            "-D",
            "1080"
        ])
        .is_err()
    );

    // `tunnel list`
    let cli = Cli::try_parse_from(["bssh", "tunnel", "list", "--host", "db01", "--json"]).unwrap();
    match cli.command {
        Some(Commands::Tunnel {
            command: TunnelCommands::List { host, json },
        }) => {
            assert_eq!(host.as_deref(), Some("db01"));
            assert!(json);
        }
        _ => panic!("expected `tunnel list`"),
    }
    assert!(Cli::try_parse_from(["bssh", "tunnel", "list"]).is_ok());

    // `tunnel up`
    let cli = Cli::try_parse_from(["bssh", "tunnel", "up", "pg", "redis"]).unwrap();
    match cli.command {
        Some(Commands::Tunnel {
            command: TunnelCommands::Up { names, host },
        }) => {
            assert_eq!(names, vec!["pg", "redis"]);
            assert_eq!(host, None);
        }
        _ => panic!("expected `tunnel up`"),
    }
    let cli = Cli::try_parse_from(["bssh", "tunnel", "up", "--host", "db01"]).unwrap();
    match cli.command {
        Some(Commands::Tunnel {
            command: TunnelCommands::Up { names, host },
        }) => {
            assert!(names.is_empty());
            assert_eq!(host.as_deref(), Some("db01"));
        }
        _ => panic!("expected `tunnel up --host`"),
    }
    assert!(Cli::try_parse_from(["bssh", "tunnel", "up"]).is_err());

    // `tunnel remove`
    let cli = Cli::try_parse_from(["bssh", "tunnel", "remove", "pg"]).unwrap();
    match cli.command {
        Some(Commands::Tunnel {
            command: TunnelCommands::Remove { name },
        }) => assert_eq!(name, "pg"),
        _ => panic!("expected `tunnel remove`"),
    }
    assert!(Cli::try_parse_from(["bssh", "tunnel", "remove"]).is_err());
}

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
