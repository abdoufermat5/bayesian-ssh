//! `bssh update` and `bssh about` commands.

use crate::cli::parser::UpdateArgs;
use crate::config::AppConfig;
use crate::services::update::{
    APP_INFO, ApplyOptions, ApplyOutcome, CosignStatus, ElevationMode, InstallMethod, ReleaseInfo,
    UpdateChannel, UpdateCheckResult, UpdateProgress, cached_update_hint, check_for_update_sync,
    detect_install_method, fetch_release_by_tag, is_newer, perform_update_sync,
    update_check_disabled_by_env,
};
use anyhow::{Context, Result, anyhow};
use chrono::Utc;
use indicatif::{ProgressBar, ProgressStyle};
use serde_json::json;
use std::io::{self, IsTerminal, Write};
use std::sync::Mutex;

/// Execute `bssh update`.
pub async fn execute_update(args: UpdateArgs, config: AppConfig) -> Result<()> {
    let channel = if args.prerelease {
        UpdateChannel::Prerelease
    } else {
        UpdateChannel::from_str_lossy(&config.updates.channel)
    };

    if args.check_background {
        if update_check_disabled_by_env() || !config.updates.auto_check {
            return Ok(());
        }
        let _ = check_for_update_sync(channel, true);
        return Ok(());
    }

    let check = if let Some(ref tag) = args.version {
        let release = fetch_release_by_tag_sync(tag.clone())?;
        let current_version = env!("CARGO_PKG_VERSION").to_string();
        let update_available = is_newer(&release.tag_name, &current_version);
        UpdateCheckResult {
            current_version,
            channel,
            install_method: detect_install_method(),
            latest: release,
            update_available,
            from_cache: false,
            checked_at: Utc::now(),
        }
    } else {
        check_for_update_sync(channel, true)?
    };

    if args.check {
        return print_check_result(&check, args.json);
    }

    if !check.update_available && !args.force {
        println!(
            "Bayesian SSH v{} is already up to date.",
            check.current_version
        );
        return Ok(());
    }

    print_update_plan(&check, &args);

    if check.install_method.supports_in_app_install()
        && !args.yes
        && io::stdin().is_terminal()
        && !confirm_prompt("Proceed with update? [y/N] ")?
    {
        println!("Update cancelled.");
        return Ok(());
    }

    let opts = ApplyOptions {
        elevation: ElevationMode::CliSudo,
        include_gui: !args.no_gui,
        require_signature: args.require_signature,
        force: args.force,
    };

    let progress = ProgressReporter::new(io::stderr().is_terminal());
    let outcome = perform_update_sync(&check.latest, &check.install_method, &opts, &|event| {
        progress.handle(event);
    })?;
    progress.finish();

    print_apply_outcome(outcome);
    Ok(())
}

/// Execute `bssh about [--json]` using local metadata and cache only (no network).
pub async fn execute_about(json_output: bool, config: AppConfig) -> Result<()> {
    let method = detect_install_method();
    let channel = UpdateChannel::from_str_lossy(&config.updates.channel);
    let cached = cached_update_hint(channel);
    let newer_version = cached
        .as_ref()
        .and_then(|(current, latest, _)| is_newer(latest, current).then(|| latest.clone()));

    if json_output {
        let payload = json!({
            "name": APP_INFO.name,
            "binary": APP_INFO.binary,
            "version": APP_INFO.version,
            "tagline": APP_INFO.tagline,
            "maintainer": APP_INFO.maintainer,
            "maintainer_url": APP_INFO.maintainer_url,
            "website_url": APP_INFO.website_url,
            "docs_url": APP_INFO.docs_url,
            "repository_url": APP_INFO.repository_url,
            "issues_url": APP_INFO.issues_url,
            "license": APP_INFO.license,
            "os": APP_INFO.os,
            "arch": APP_INFO.arch,
            "platform": format!("{}/{}", APP_INFO.os, APP_INFO.arch),
            "install_method": method.display_label(),
            "channel": channel.as_str(),
            "update_available": newer_version.is_some(),
            "latest_version": newer_version,
        });
        println!("{}", serde_json::to_string_pretty(&payload)?);
        return Ok(());
    }

    println!("{} (bssh) v{}", APP_INFO.name, APP_INFO.version);
    println!("{}", APP_INFO.tagline);
    println!();
    println!(
        "Maintainer:  {} ({})",
        APP_INFO.maintainer, APP_INFO.maintainer_url
    );
    println!("Website:     {}", APP_INFO.website_url);
    println!("Docs:        {}", APP_INFO.docs_url);
    println!("Repository:  {}", APP_INFO.repository_url);
    println!("Issues:      {}", APP_INFO.issues_url);
    println!("License:     {}", APP_INFO.license);
    println!("Platform:    {}/{}", APP_INFO.os, APP_INFO.arch);
    println!("Install:     {}", method.display_label());
    if let Some(latest) = newer_version {
        println!(
            "Update:      v{} -> v{latest} (run 'bssh update')",
            APP_INFO.version
        );
    }

    Ok(())
}

fn print_check_result(check: &UpdateCheckResult, json_output: bool) -> Result<()> {
    let upgrade_command = check
        .install_method
        .native_upgrade_command(&check.latest.tag_name);

    if json_output {
        let payload = json!({
            "current_version": check.current_version,
            "latest_version": check.latest.version,
            "tag_name": check.latest.tag_name,
            "prerelease": check.latest.prerelease,
            "update_available": check.update_available,
            "channel": check.channel.as_str(),
            "install_method": check.install_method.display_label(),
            "release_url": check.latest.html_url,
            "upgrade_command": upgrade_command,
        });
        println!("{}", serde_json::to_string_pretty(&payload)?);
        return Ok(());
    }

    println!("Current version: v{}", check.current_version);
    println!(
        "Latest version:  v{} ({}{})",
        check.latest.version,
        check.channel.as_str(),
        if check.latest.prerelease {
            ", prerelease"
        } else {
            ""
        }
    );
    println!("Install method:  {}", check.install_method.display_label());

    if !check.update_available {
        println!();
        println!(
            "Bayesian SSH v{} is already up to date.",
            check.current_version
        );
        return Ok(());
    }

    let summary_lines: Vec<&str> = check
        .latest
        .body
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(5)
        .collect();
    if !summary_lines.is_empty() {
        println!();
        println!("Release notes:");
        for line in summary_lines {
            println!("  {line}");
        }
    }

    println!();
    println!("Release URL: {}", check.latest.html_url);
    if check.install_method.supports_in_app_install() {
        println!("Run 'bssh update' to install.");
    } else if let Some(cmd) = upgrade_command {
        println!("Upgrade with: {cmd}");
    }

    Ok(())
}

fn print_update_plan(check: &UpdateCheckResult, args: &UpdateArgs) {
    println!(
        "Updating Bayesian SSH: v{} -> v{} ({})",
        check.current_version, check.latest.version, check.latest.tag_name
    );
    println!("Install method: {}", check.install_method.display_label());
    println!(
        "Strategy:       {}",
        describe_strategy(&check.install_method, !args.no_gui)
    );
}

fn describe_strategy(method: &InstallMethod, include_gui: bool) -> &'static str {
    match method {
        InstallMethod::DebianPackage { .. } => "download and verify .deb, install via dpkg/apt",
        InstallMethod::RpmPackage { .. } => "download and verify .rpm, install via rpm/dnf",
        InstallMethod::StandaloneBinary { has_gui, .. } if *has_gui && include_gui => {
            "download and replace CLI + GUI binaries atomically"
        }
        InstallMethod::StandaloneBinary { .. } => "download and replace CLI binary atomically",
        InstallMethod::Snap => "manual upgrade via snap",
        InstallMethod::Flatpak => "manual upgrade via flatpak",
        InstallMethod::Cargo => "manual upgrade via cargo",
        InstallMethod::DevBuild => "manual rebuild from source",
    }
}

fn print_apply_outcome(outcome: ApplyOutcome) {
    match outcome {
        ApplyOutcome::Installed {
            version,
            verification,
            needs_restart,
        } => {
            println!("✓ Updated Bayesian SSH to v{version}");
            println!(
                "  SHA-256: {}",
                if verification.sha256_verified {
                    "Verified"
                } else {
                    "Not verified"
                }
            );
            let cosign_label = match verification.cosign_status {
                CosignStatus::Verified => "Verified".to_string(),
                CosignStatus::SkippedNoCosign => {
                    "Skipped (install cosign to verify provenance)".to_string()
                }
                CosignStatus::Failed(reason) => format!("Failed ({reason})"),
            };
            println!("  Cosign:  {cosign_label}");
            if needs_restart {
                println!(
                    "  Note:    Restart the Bayesian SSH desktop app to use the updated version."
                );
            }
        }
        ApplyOutcome::ManualCommandRequired {
            command,
            downloaded_path,
            reason,
        } => {
            println!("{reason}");
            if let Some(path) = downloaded_path {
                println!("Downloaded package: {}", path.display());
            }
            println!("Run this command to upgrade:");
            println!("  {command}");
        }
        ApplyOutcome::AlreadyUpToDate { version } => {
            println!("Bayesian SSH v{version} is already up to date.");
        }
    }
}

fn confirm_prompt(prompt: &str) -> Result<bool> {
    print!("{prompt}");
    io::stdout().flush().context("failed to flush stdout")?;
    let mut input = String::new();
    io::stdin()
        .read_line(&mut input)
        .context("failed to read confirmation input")?;
    let answer = input.trim().to_ascii_lowercase();
    Ok(answer == "y" || answer == "yes")
}

fn fetch_release_by_tag_sync(tag: String) -> Result<ReleaseInfo> {
    let run = move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .context("failed to create tokio runtime for release lookup")?;
        rt.block_on(fetch_release_by_tag(&tag))
    };
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::spawn(run)
            .join()
            .map_err(|_| anyhow!("release lookup worker thread panicked"))?
    } else {
        run()
    }
}

struct ProgressState {
    bar: Option<ProgressBar>,
    active_asset: Option<String>,
}

struct ProgressReporter {
    interactive: bool,
    state: Mutex<ProgressState>,
}

impl ProgressReporter {
    fn new(interactive: bool) -> Self {
        Self {
            interactive,
            state: Mutex::new(ProgressState {
                bar: None,
                active_asset: None,
            }),
        }
    }

    fn handle(&self, event: UpdateProgress) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        match event {
            UpdateProgress::Checking => {}
            UpdateProgress::Downloading {
                asset,
                bytes_done,
                bytes_total,
            } => {
                if !self.interactive {
                    return;
                }
                if state.active_asset.as_deref() != Some(asset.as_str()) {
                    if let Some(old) = state.bar.take() {
                        old.finish_and_clear();
                    }
                    let bar = match bytes_total {
                        Some(total) => {
                            let pb = ProgressBar::new(total);
                            if let Ok(style) = ProgressStyle::with_template(
                                "  {msg} [{bar:30.cyan/blue}] {bytes}/{total_bytes} ({eta})",
                            ) {
                                pb.set_style(style.progress_chars("=>-"));
                            }
                            pb
                        }
                        None => {
                            let pb = ProgressBar::new_spinner();
                            if let Ok(style) =
                                ProgressStyle::with_template("  {spinner} {msg} {bytes}")
                            {
                                pb.set_style(style);
                            }
                            pb
                        }
                    };
                    bar.set_message(asset.clone());
                    state.active_asset = Some(asset);
                    state.bar = Some(bar);
                }
                if let Some(ref bar) = state.bar {
                    if let Some(total) = bytes_total {
                        bar.set_length(total);
                    }
                    bar.set_position(bytes_done);
                }
            }
            UpdateProgress::Verifying => {
                clear_bar(&mut state);
                eprintln!("Verifying checksum and signature...");
            }
            UpdateProgress::Installing => {
                clear_bar(&mut state);
                eprintln!("Installing update...");
            }
            UpdateProgress::Complete { .. } | UpdateProgress::Failed(_) => {
                clear_bar(&mut state);
            }
        }
    }

    fn finish(&self) {
        if let Ok(mut state) = self.state.lock() {
            clear_bar(&mut state);
        }
    }
}

fn clear_bar(state: &mut ProgressState) {
    state.active_asset = None;
    if let Some(bar) = state.bar.take() {
        bar.finish_and_clear();
    }
}

#[cfg(test)]
mod tests {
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
}
