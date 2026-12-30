//! `bssh ai ca`.

use super::setup::{print_script, resolve_targets};
use crate::cli::parser_ai::{AiArgsCa, AiCaCommands};
use crate::cli::utils::{MAX_PARALLEL_HOSTS, confirm};
use crate::config::AppConfig;
use crate::services::ai::exec::AiExecutor;
use crate::services::ai::{cert, hostsetup};
use anyhow::{Result, bail};
use std::sync::Arc;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

/// Run the `ai ca` subcommand.
///
/// # Errors
/// Returns an error when the CA cannot be created, read, or trusted on a host.
pub async fn execute(args: AiArgsCa, config: AppConfig) -> Result<()> {
    match args.command {
        AiCaCommands::Init => init(&config),
        AiCaCommands::Show => show(&config),
        AiCaCommands::Trust {
            target,
            tag,
            dry_run,
            yes,
        } => {
            let step = if dry_run {
                TrustStep::DryRun
            } else if yes {
                TrustStep::AssumeYes
            } else {
                TrustStep::Ask
            };
            trust(
                &config,
                TrustRequest {
                    target: target.as_deref(),
                    tag: tag.as_deref(),
                    step,
                },
            )
            .await
        }
    }
}

fn init(config: &AppConfig) -> Result<()> {
    let passphrase = std::env::var(cert::CA_PASSPHRASE_ENV)
        .ok()
        .filter(|p| !p.is_empty());
    let pub_line = cert::init_ca(config, passphrase.as_deref())?;
    println!("Local CA created in {}", cert::ca_dir(config).display());
    println!("Fingerprint: {}", cert::ca_fingerprint(config)?);
    if passphrase.is_some() {
        println!(
            "The private key is sealed with the passphrase from {}: set it again whenever an \
             agent run needs to issue certificates.",
            cert::CA_PASSPHRASE_ENV
        );
    } else {
        println!(
            "The private key is a 0600 file in a 0700 directory. Agent runs have no terminal \
             to ask for a passphrase; to seal it, remove the CA directory and run `ca init` \
             again with {} set.",
            cert::CA_PASSPHRASE_ENV
        );
    }
    println!("\nPublic key:\n{pub_line}");
    println!("\nNext: `bssh ai ca trust <host>` makes a host accept certificates from this CA.");
    Ok(())
}

fn show(config: &AppConfig) -> Result<()> {
    let line = cert::ca_public_key(config)?;
    println!("{line}");
    eprintln!("fingerprint {}", cert::ca_fingerprint(config)?);
    Ok(())
}

/// How far `ca trust` goes: print, ask, or run without asking.
enum TrustStep {
    /// Print the script and stop (`--dry-run`).
    DryRun,
    /// Ask before running it.
    Ask,
    /// Run it without asking (`--yes`).
    AssumeYes,
}

/// The hosts `ca trust` covers and how far it may go.
struct TrustRequest<'a> {
    target: Option<&'a str>,
    tag: Option<&'a str>,
    step: TrustStep,
}

async fn trust(config: &AppConfig, request: TrustRequest<'_>) -> Result<()> {
    let TrustRequest { target, tag, step } = request;
    let ca_pub = cert::ca_public_key(config)?;
    let script = hostsetup::trust_script(&ca_pub)?;
    let targets = resolve_targets(target, tag, "ai ca trust", config).await?;
    if targets.is_empty() {
        println!("No connections match.");
        return Ok(());
    }
    let names: Vec<&str> = targets.iter().map(|c| c.name.as_str()).collect();
    println!(
        "bssh ai ca trust will run this script as root on {} host(s): {}\n",
        targets.len(),
        names.join(", ")
    );
    print_script(&script);
    println!(
        "\nsshd will accept certificates from the CA {} for the principal {} and only for the \
         account {} (checked with `sshd -t` before the reload; rolled back if it fails).\n",
        cert::ca_fingerprint(config)?,
        cert::AGENT_PRINCIPAL,
        hostsetup::AGENT_USER
    );
    match step {
        TrustStep::DryRun => {
            println!("Dry run: nothing was changed.");
            return Ok(());
        }
        TrustStep::Ask => {
            if !confirm("Run it?", false)? {
                println!("Cancelled.");
                return Ok(());
            }
        }
        TrustStep::AssumeYes => {}
    }

    let exec = Arc::new(AiExecutor::new(config));
    let script = Arc::new(script);
    let ca_pub = Arc::new(ca_pub);
    let host_key_policy = config.transport.host_key_policy();
    let semaphore = Arc::new(Semaphore::new(MAX_PARALLEL_HOSTS));
    let mut set = JoinSet::new();

    for (idx, conn) in targets.into_iter().enumerate() {
        let exec = Arc::clone(&exec);
        let script = Arc::clone(&script);
        let ca_pub = Arc::clone(&ca_pub);
        let semaphore = Arc::clone(&semaphore);
        set.spawn(async move {
            let _permit = semaphore.acquire_owned().await.ok();
            let mut stdout_lines = Vec::new();
            let mut stderr_lines = Vec::new();
            match hostsetup::run_root_script(&conn, exec.as_ref(), &script, true, host_key_policy)
                .await
            {
                Ok(run) if run.exit_code == 0 => {
                    stdout_lines.extend(run.output.lines().map(str::to_owned));
                }
                Ok(run) => {
                    stderr_lines.extend(run.output.lines().map(str::to_owned));
                    stderr_lines.push(format!("trust failed (exit {})", run.exit_code));
                    return (idx, conn, stdout_lines, stderr_lines, true);
                }
                Err(e) => {
                    stderr_lines.push(format!("trust failed: {e:#}"));
                    return (idx, conn, stdout_lines, stderr_lines, true);
                }
            }
            let report = hostsetup::check_host(&conn, exec.as_ref(), Some(&ca_pub)).await;
            let failed = match (report.ca_trusted, report.agent_user) {
                (Some(true), true) => {
                    stdout_lines.push("verified: CA trusted, certificates will work".to_string());
                    false
                }
                (Some(true), false) => {
                    stdout_lines.push(format!(
                        "CA trusted, but the user {} does not exist yet: run `bssh ai setup {}`",
                        hostsetup::AGENT_USER,
                        conn.name
                    ));
                    false
                }
                _ => {
                    stderr_lines.push(
                        "the script ran but sshd does not report the CA as trusted".to_string(),
                    );
                    true
                }
            };
            (idx, conn, stdout_lines, stderr_lines, failed)
        });
    }

    let mut results = Vec::new();
    while let Some(joined) = set.join_next().await {
        match joined {
            Ok(entry) => results.push(entry),
            Err(e) => bail!("trust task failed: {e}"),
        }
    }
    results.sort_by_key(|(idx, _, _, _, _)| *idx);

    let mut failed = 0usize;
    for (_, conn, stdout_lines, stderr_lines, host_failed) in results {
        println!("== {} ({}@{})", conn.name, conn.user, conn.host);
        for line in stdout_lines {
            println!("   {line}");
        }
        for line in stderr_lines {
            eprintln!("   {line}");
        }
        if host_failed {
            failed += 1;
        }
    }
    if failed > 0 {
        bail!("trust failed on {failed} host(s)");
    }
    Ok(())
}
