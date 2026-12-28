use super::*;
use crate::cli::parser::{Cli, Commands};
use clap::Parser;

#[test]
fn update_cli_flags_parse() {
    let cli = Cli::try_parse_from([
        "bssh",
        "update",
        "--check",
        "--json",
        "--prerelease",
        "--version",
        "v3.0.0",
        "-y",
        "--force",
        "--no-gui",
        "--require-signature",
    ])
    .unwrap();
    match cli.command {
        Some(Commands::Update(args)) => {
            assert!(args.check);
            assert!(args.json);
            assert!(args.prerelease);
            assert_eq!(args.version.as_deref(), Some("v3.0.0"));
            assert!(args.yes);
            assert!(args.force);
            assert!(args.no_gui);
            assert!(args.require_signature);
            assert!(!args.check_background);
        }
        _ => panic!("expected Commands::Update"),
    }
}

#[test]
fn update_background_flag_parses_and_defaults_false() {
    let default_cli = Cli::try_parse_from(["bssh", "update"]).unwrap();
    match default_cli.command {
        Some(Commands::Update(args)) => {
            assert!(!args.check);
            assert!(!args.check_background);
            assert!(!args.yes);
            assert!(!args.force);
            assert!(!args.no_gui);
            assert!(!args.require_signature);
            assert_eq!(args.version, None);
        }
        _ => panic!("expected Commands::Update"),
    }

    let bg_cli = Cli::try_parse_from(["bssh", "update", "--check-background"]).unwrap();
    match bg_cli.command {
        Some(Commands::Update(args)) => assert!(args.check_background),
        _ => panic!("expected Commands::Update"),
    }
}

#[test]
fn about_cli_parses() {
    let cli = Cli::try_parse_from(["bssh", "about"]).unwrap();
    assert!(matches!(cli.command, Some(Commands::About { json: false })));

    let json_cli = Cli::try_parse_from(["bssh", "about", "--json"]).unwrap();
    assert!(matches!(
        json_cli.command,
        Some(Commands::About { json: true })
    ));
}

#[test]
fn describe_strategy_respects_no_gui_flag() {
    let method = InstallMethod::StandaloneBinary {
        install_dir: std::path::PathBuf::from("/usr/local/bin"),
        has_gui: true,
        has_mux: false,
        writable: true,
    };
    assert!(describe_strategy(&method, true).contains("CLI + GUI"));
    assert!(!describe_strategy(&method, false).contains("GUI"));
}
