use clap::Parser;
use std::io::IsTerminal;
use tracing::{debug, info};
use tracing_subscriber::filter::LevelFilter;

use bayesian_ssh::cli::Cli;
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::errors;
use bayesian_ssh::services::update as update_service;

/// Convert log level string to tracing LevelFilter
fn parse_log_level(level: &str) -> LevelFilter {
    match level.to_lowercase().as_str() {
        "trace" => LevelFilter::TRACE,
        "debug" => LevelFilter::DEBUG,
        "info" => LevelFilter::INFO,
        "warn" | "warning" => LevelFilter::WARN,
        "error" => LevelFilter::ERROR,
        "off" | "none" => LevelFilter::OFF,
        _ => LevelFilter::WARN, // Default to WARN for invalid values
    }
}

fn init_tracing(log_level: LevelFilter) {
    let format = tracing_subscriber::fmt::format()
        .with_target(false)
        .compact();

    // Logs go to stderr so stdout stays clean for data output
    // (`export` to stdout, `exec`, `completions`, piping in scripts).
    tracing_subscriber::fmt()
        .event_format(format)
        .with_max_level(log_level)
        .with_writer(std::io::stderr)
        .init();
}

fn main() -> anyhow::Result<()> {
    // Parse command line arguments first
    let cli = Cli::parse();
    let is_quiet = cli.is_quiet();

    // Fast path for commands that do not need AppConfig or a Tokio runtime
    // (`completions`, `env`, `_complete envs`).
    if !cli.needs_config() {
        if !is_quiet
            && let Ok(level) = std::env::var("RUST_LOG")
            && !level.trim().is_empty()
        {
            init_tracing(parse_log_level(level.trim()));
        }

        if let Err(e) = cli.execute_without_config() {
            if e.downcast_ref::<errors::SilentExit>().is_some() {
                std::process::exit(1);
            }
            errors::report_cli_error(&e);
            if !is_quiet {
                debug!("Error executing command: {e:?}");
            }
            std::process::exit(1);
        }
        return Ok(());
    }

    // Load configuration first (before initializing logging)
    let config = match AppConfig::load(cli.env.clone()) {
        Ok(config) => config,
        Err(e) => {
            errors::report_cli_error(&e);
            std::process::exit(1);
        }
    };

    let env_prefix = format!("[{}] ", config.environment);
    let passive_check_channel = if !is_quiet
        && cli.allows_passive_update_check()
        && std::io::stderr().is_terminal()
        && config.updates.auto_check
        && !update_service::update_check_disabled_by_env()
    {
        Some(update_service::UpdateChannel::from_str_lossy(
            &config.updates.channel,
        ))
    } else {
        None
    };

    if !is_quiet {
        // Initialize logging with the configured log level and environment prefix.
        // `RUST_LOG=info` (or debug, ...) overrides the configured level.
        let log_level = match std::env::var("RUST_LOG") {
            Ok(level) if !level.trim().is_empty() => parse_log_level(level.trim()),
            _ => parse_log_level(&config.log_level),
        };
        init_tracing(log_level);

        if log_level >= LevelFilter::INFO {
            info!("{}Starting Bayesian SSH...", env_prefix);
        }
    }

    // Execute CLI command (builds a Tokio runtime lazily only for async commands)
    if let Err(e) = cli.execute_sync(config) {
        if e.downcast_ref::<errors::SilentExit>().is_some() {
            std::process::exit(1);
        }
        errors::report_cli_error(&e);
        if !is_quiet {
            debug!("Error executing command: {e:?}");
        }
        std::process::exit(1);
    }

    if !is_quiet {
        info!("{}Bayesian SSH completed successfully", env_prefix);
    }

    if let Some(channel) = passive_check_channel {
        maybe_notify_update(channel);
    }
    Ok(())
}

fn maybe_notify_update(channel: update_service::UpdateChannel) {
    match update_service::cached_update_hint(channel) {
        Some((current, latest, is_stale)) => {
            if update_service::is_newer(&latest, &current) {
                let style = bayesian_ssh::ui::Style::stderr();
                let arrow = style.glyph(bayesian_ssh::ui::Glyph::Arrow);
                let msg =
                    format!("Update available: v{current} {arrow} v{latest} (run 'bssh update')");
                eprintln!("\n{}", style.paint(bayesian_ssh::ui::Tone::Dim, &msg));
            }
            if is_stale {
                update_service::spawn_background_cache_refresh();
            }
        }
        None => {
            update_service::spawn_background_cache_refresh();
        }
    }
}
