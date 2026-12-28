use super::super::Cli;
use clap::Parser;

#[test]
fn sync_commands_do_not_require_tokio() {
    for args in [
        vec!["bssh", "list"],
        vec!["bssh", "stats"],
        vec!["bssh", "groups"],
        vec!["bssh", "why", "web"],
        vec!["bssh", "alias", "list"],
        vec!["bssh", "env", "list"],
        vec!["bssh", "completions", "bash"],
        vec!["bssh", "_complete", "hosts", "web"],
        vec!["bssh", "tunnel", "list"],
        vec!["bssh", "snippet", "list"],
        vec!["bssh", "history"],
        vec!["bssh", "audit"],
        vec!["bssh", "diagnose", "-c", "ls", "-e", "1"],
        vec!["bssh", "mux", "probe"],
        vec!["bssh", "schedule", "list"],
        vec!["bssh", "schedule", "show", "nightly"],
        vec![
            "bssh",
            "schedule",
            "add",
            "nightly",
            "--preset",
            "daily_0200",
            "--backup",
        ],
        vec!["bssh", "schedule", "edit", "nightly", "--timeout", "120"],
        vec!["bssh", "schedule", "enable", "nightly"],
        vec!["bssh", "schedule", "disable", "nightly"],
        vec!["bssh", "schedule", "remove", "nightly"],
        vec!["bssh", "schedule", "history"],
        vec!["bssh", "schedule", "logs", "deadbeef"],
        vec!["bssh", "schedule", "install-timer"],
    ] {
        let cli = Cli::try_parse_from(&args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
        assert!(
            !cli.requires_tokio(),
            "expected {args:?} to run without Tokio"
        );
    }
}

#[test]
fn async_commands_require_tokio() {
    for args in [
        vec!["bssh", "connect", "web"],
        vec!["bssh", "ping", "web"],
        vec!["bssh", "exec", "web", "--", "uptime"],
        vec!["bssh", "tunnel", "up", "db"],
        vec!["bssh", "snippet", "run", "disk", "web"],
        vec!["bssh", "replay", "abcdef12"],
        vec!["bssh", "proxy", "web", "-D", "1080"],
        vec!["bssh", "audit", "--pqc"],
        vec!["bssh", "schedule", "run", "nightly"],
        vec!["bssh", "schedule", "run", "nightly", "--dry-run"],
        vec!["bssh", "schedule", "tick"],
        vec!["bssh", "schedule", "daemon"],
    ] {
        let cli = Cli::try_parse_from(&args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
        assert!(cli.requires_tokio(), "expected {args:?} to require Tokio");
    }
}

#[test]
fn quiet_and_configless_commands_match_expectations() {
    let comp = Cli::try_parse_from(["bssh", "completions", "zsh"]).unwrap();
    assert!(comp.is_quiet());
    assert!(!comp.needs_config());

    let dyn_hosts = Cli::try_parse_from(["bssh", "_complete", "hosts", "w"]).unwrap();
    assert!(dyn_hosts.is_quiet());
    assert!(dyn_hosts.needs_config());

    let dyn_envs = Cli::try_parse_from(["bssh", "_complete", "envs", "d"]).unwrap();
    assert!(dyn_envs.is_quiet());
    assert!(!dyn_envs.needs_config());

    let env_cmd = Cli::try_parse_from(["bssh", "env", "list"]).unwrap();
    assert!(!env_cmd.is_quiet());
    assert!(!env_cmd.needs_config());

    let update_cmd = Cli::try_parse_from(["bssh", "update", "--check"]).unwrap();
    assert!(!update_cmd.requires_tokio());
    assert!(update_cmd.needs_config());
    assert!(!update_cmd.allows_passive_update_check());

    let about_cmd = Cli::try_parse_from(["bssh", "about"]).unwrap();
    assert!(!about_cmd.requires_tokio());
    assert!(about_cmd.needs_config());
    assert!(!about_cmd.allows_passive_update_check());
}

#[test]
fn passive_update_check_exclusions() {
    for args in [
        vec!["bssh", "update"],
        vec!["bssh", "about"],
        vec!["bssh", "completions", "bash"],
        vec!["bssh", "exec", "web", "--", "uptime"],
        vec!["bssh", "export"],
        vec!["bssh", "ai", "status"],
        vec!["bssh", "_complete", "hosts", "w"],
        vec!["bssh", "schedule", "tick"],
        vec!["bssh", "schedule", "daemon", "--interval", "10"],
    ] {
        let cli = Cli::try_parse_from(&args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
        assert!(
            !cli.allows_passive_update_check(),
            "expected {args:?} to suppress passive update check"
        );
    }

    for args in [
        vec!["bssh", "list"],
        vec!["bssh", "stats"],
        vec!["bssh", "schedule", "list"],
        vec!["bssh", "schedule", "run", "nightly", "--dry-run"],
    ] {
        let cli = Cli::try_parse_from(&args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
        assert!(
            cli.allows_passive_update_check(),
            "expected {args:?} to allow passive update check"
        );
    }
}
