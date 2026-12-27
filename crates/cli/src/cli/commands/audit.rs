//! Security auditor subcommand (`bssh audit`)

use crate::config::{AppConfig, HostKeyPolicy};
use crate::database::Database;
use crate::services::pqc::audit::{probe_host_kex, summarize_fleet};
use crate::services::pqc::ssh_kex::KexClassification;
use crate::ui::{Glyph, KvList, Style, Tone, heading};
use anyhow::Result;
use chrono::Utc;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const MAX_CONCURRENT_PQC_PROBES: usize = 16;

#[derive(Debug, PartialEq, Eq)]
pub enum AuditSeverity {
    Critical,
    Warning,
    Info,
}

pub struct AuditFinding {
    pub severity: AuditSeverity,
    pub title: String,
    pub description: String,
    pub remediation: String,
}

pub async fn execute(
    fix: bool,
    pqc: bool,
    timeout: u64,
    json: bool,
    config: AppConfig,
) -> Result<()> {
    if pqc {
        return execute_pqc_audit(timeout, json, config).await;
    }

    let style = Style::terminal();

    if fix {
        println!(
            "{} Fixing overly permissive file and directory permissions...",
            style.mark(Glyph::Running)
        );
        let repaired = fix_permissions(&config)?;
        println!(
            "{} Repaired permissions for {} item(s).\n",
            style.mark(Glyph::Ok),
            repaired
        );
    }

    let mut findings: Vec<AuditFinding> = Vec::new();
    let database = Database::new(&config)?;
    let connections = database.list_connections(None, false)?;

    let meta = format!("env: {}", config.environment);
    println!("{}", heading(&style, "Security Audit Report", Some(&meta)));

    // 1. Audit Transport Security Settings
    if config.transport.host_key_policy() == HostKeyPolicy::Off {
        findings.push(AuditFinding {
            severity: AuditSeverity::Critical,
            title: "StrictHostKeyChecking Disabled".into(),
            description: "Global strict host key checking is set to 'off'. This exposes connections to Man-in-the-Middle (MITM) attacks.".into(),
            remediation: "Set strict_host_key_checking to 'accept-new' or 'strict' in config.".into(),
        });
    }

    // 2. Audit Config & DB Permissions
    let config_dir = dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("~/.config"))
        .join("bayesian-ssh");
    if let Ok(meta) = fs::metadata(&config_dir) {
        let mode = meta.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            findings.push(AuditFinding {
                severity: AuditSeverity::Warning,
                title: "Config Directory Permissions Overly Permissive".into(),
                description: format!("Directory {} mode is {:04o} (expected 0700). Other local users may read/write configuration.", config_dir.display(), mode),
                remediation: format!("Run 'bssh audit --fix' or 'chmod 700 {}'", config_dir.display()),
            });
        }
    }

    if let Ok(meta) = fs::metadata(&config.database_path) {
        let mode = meta.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            findings.push(AuditFinding {
                severity: AuditSeverity::Warning,
                title: "Database File Permissions Overly Permissive".into(),
                description: format!("Database file {} mode is {:04o} (expected 0600). Other local users may view connection records.", config.database_path.display(), mode),
                remediation: format!("Run 'bssh audit --fix' or 'chmod 600 {}'", config.database_path.display()),
            });
        }
    }

    // 3. Audit Local SSH Keys (Permissions & Weak Algorithms)
    if let Some(ssh_dir) = dirs::home_dir().map(|h| h.join(".ssh"))
        && ssh_dir.exists()
        && let Ok(entries) = fs::read_dir(&ssh_dir)
    {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() {
                let filename = path.file_name().unwrap_or_default().to_string_lossy();
                if filename.starts_with("id_dsa") {
                    findings.push(AuditFinding {
                                severity: AuditSeverity::Warning,
                                title: format!("Deprecated Weak Key Algorithm: {}", filename),
                                description: format!("Key file {} uses DSA, which is cryptographically weak and deprecated in OpenSSH.", path.display()),
                                remediation: "Migrate to Ed25519 or RSA-4096 using 'bssh key generate'.".into(),
                            });
                }

                if is_private_key_candidate(&path)
                    && let Ok(meta) = fs::metadata(&path)
                {
                    let mode = meta.permissions().mode() & 0o777;
                    if mode & 0o077 != 0 {
                        findings.push(AuditFinding {
                            severity: AuditSeverity::Warning,
                            title: format!("Insecure Private Key Permissions: {}", filename),
                            description: format!(
                                "Key file {} mode is {:04o} (expected 0600).",
                                path.display(),
                                mode
                            ),
                            remediation: format!(
                                "Run 'bssh audit --fix' or 'chmod 600 {}'",
                                path.display()
                            ),
                        });
                    }
                }
            }
        }
    }

    // 4. Audit Connections Setup
    let now = Utc::now();
    let mut password_only_count = 0;
    let mut stale_count = 0;

    for conn in &connections {
        // Check authentication mode
        if conn.key_path.is_none() && !conn.use_kerberos {
            password_only_count += 1;
        }

        // Check stale connections (>90 days)
        if let Some(ref last_used) = conn.last_used {
            let days = (now - *last_used).num_days();
            if days > 90 {
                stale_count += 1;
            }
        }
    }

    if password_only_count > 0 {
        findings.push(AuditFinding {
            severity: AuditSeverity::Info,
            title: format!("{} Connection(s) Relying on Interactive Password Auth", password_only_count),
            description: "Connections without explicit SSH identity keys or Kerberos rely on password authentication or agent fallback.".into(),
            remediation: "Assign explicit SSH keys or generate new keypairs via 'bssh key generate'.".into(),
        });
    }

    if stale_count > 0 {
        findings.push(AuditFinding {
            severity: AuditSeverity::Info,
            title: format!("{} Stale Connection(s) Unused for >90 Days", stale_count),
            description:
                "Unused connection entries increase attack surface and clutter session inventory."
                    .into(),
            remediation: "Review and remove inactive servers via 'bssh remove <name>'.".into(),
        });
    }

    // 5. Compute Security Score
    let mut score = 100i32;
    for finding in &findings {
        match finding.severity {
            AuditSeverity::Critical => score -= 25,
            AuditSeverity::Warning => score -= 10,
            AuditSeverity::Info => score -= 2,
        }
    }
    score = score.max(0);

    let (grade, color_label, score_tone) = match score {
        90..=100 => ("A+", "EXCELLENT", Tone::Ok),
        80..=89 => ("A", "GOOD", Tone::Ok),
        70..=79 => ("B", "MODERATE", Tone::Warn),
        60..=69 => ("C", "NEEDS IMPROVEMENT", Tone::Warn),
        _ => ("F", "CRITICAL RISK", Tone::Bad),
    };

    let dot = style.glyph(Glyph::Dot);
    let mut summary = KvList::new();
    summary.push(
        "Score",
        style.paint(
            score_tone,
            &format!("{score}/100 (Grade {grade} {dot} {color_label})"),
        ),
    );
    summary.push("Findings", findings.len().to_string());
    println!("{}", summary.render(&style).trim_end_matches('\n'));

    if findings.is_empty() {
        println!(
            "\n{} No security issues found. Your SSH environment is cleanly configured.",
            style.mark(Glyph::Ok)
        );
    } else {
        for (idx, finding) in findings.iter().enumerate() {
            let (mark, badge) = match finding.severity {
                AuditSeverity::Critical => {
                    (style.mark(Glyph::Bad), style.paint(Tone::Bad, "CRITICAL"))
                }
                AuditSeverity::Warning => {
                    (style.mark(Glyph::Ask), style.paint(Tone::Warn, "WARNING"))
                }
                AuditSeverity::Info => (
                    style.paint(Tone::Info, style.glyph(Glyph::Dot)),
                    style.paint(Tone::Info, "INFO"),
                ),
            };
            println!(
                "\n{}. {} [{}] {}",
                style.paint(Tone::Dim, &(idx + 1).to_string()),
                mark,
                badge,
                style.paint(Tone::Strong, &finding.title)
            );
            println!(
                "   {} {}",
                style.paint(Tone::Dim, "Description:"),
                finding.description
            );
            println!(
                "   {} {}",
                style.paint(Tone::Dim, "Remediation:"),
                style.paint(Tone::Info, &finding.remediation)
            );
        }
    }

    Ok(())
}

/// Returns true for out-of-band URI targets (`pve://`, `vsphere://`, `k8s://`,
/// `docker://`, `ssm://`, etc.) that should not be TCP-probed as SSH hosts.
fn is_uri_only_target(host: &str) -> bool {
    let lower = host.trim().to_ascii_lowercase();
    if let Some((scheme, _)) = lower.split_once("://") {
        !scheme.is_empty() && scheme != "ssh"
    } else {
        false
    }
}

async fn execute_pqc_audit(timeout: u64, json: bool, config: AppConfig) -> Result<()> {
    let database = Database::new(&config)?;
    let connections = database.list_connections(None, false)?;

    let mut targets = Vec::with_capacity(connections.len());
    let mut skipped = 0usize;
    for conn in connections {
        if is_uri_only_target(&conn.host) {
            skipped += 1;
        } else {
            targets.push((conn.host, conn.port));
        }
    }

    let semaphore = Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_PQC_PROBES));
    let timeout_dur = Duration::from_secs(timeout);
    let mut join_set = tokio::task::JoinSet::new();

    for (host, port) in targets {
        let sem = Arc::clone(&semaphore);
        join_set.spawn(async move {
            let permit = sem.acquire_owned().await;
            let result = probe_host_kex(&host, port, timeout_dur).await;
            drop(permit);
            result
        });
    }

    let mut results = Vec::new();
    while let Some(res) = join_set.join_next().await {
        if let Ok(probe_result) = res {
            results.push(probe_result);
        }
    }
    results.sort_by(|a, b| a.host.cmp(&b.host).then(a.port.cmp(&b.port)));

    let report = summarize_fleet(&results);
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    let style = Style::terminal();
    let meta = format!("env: {} · timeout: {}s", config.environment, timeout);
    println!(
        "{}",
        heading(&style, "Post-Quantum KEX Readiness Report", Some(&meta))
    );

    let readiness_tone = if report.total_hosts == 0 {
        Tone::Dim
    } else if report.readiness_percent >= 80.0 {
        Tone::Ok
    } else if report.readiness_percent >= 40.0 {
        Tone::Warn
    } else {
        Tone::Bad
    };

    let mut summary = KvList::new();
    summary.push(
        "Readiness",
        style.paint(readiness_tone, &format!("{:.1}%", report.readiness_percent)),
    );
    summary.push("Total hosts", report.total_hosts.to_string());
    summary.push(
        "Post-Quantum",
        style.paint(Tone::Ok, &report.pq_count.to_string()),
    );
    summary.push(
        "Classical",
        style.paint(Tone::Warn, &report.classical_count.to_string()),
    );
    summary.push(
        "Unreachable",
        style.paint(Tone::Dim, &report.unreachable_count.to_string()),
    );
    if skipped > 0 {
        summary.push("Skipped URIs", skipped.to_string());
    }
    println!("{}", summary.render(&style).trim_end_matches('\n'));

    if !report.results.is_empty() {
        println!("\n{}", style.paint(Tone::Strong, "Hosts"));
        for r in &report.results {
            if !r.reachable {
                let err = r.error.as_deref().unwrap_or("unreachable");
                println!(
                    "  {} {}:{} {}",
                    style.mark(Glyph::Bad),
                    r.host,
                    r.port,
                    style.paint(Tone::Dim, err)
                );
                continue;
            }
            let (mark, tone, alg) = match &r.best_kex {
                KexClassification::PostQuantum { algorithm } => {
                    (style.mark(Glyph::Ok), Tone::Ok, algorithm.as_str())
                }
                KexClassification::Classical { algorithm } => {
                    (style.mark(Glyph::Ask), Tone::Warn, algorithm.as_str())
                }
                KexClassification::Unknown => (style.mark(Glyph::Bad), Tone::Bad, "unknown"),
            };
            println!(
                "  {} {}:{} {}",
                mark,
                r.host,
                r.port,
                style.paint(tone, alg)
            );
        }
    }

    if !report.remediation_queue.is_empty() {
        println!("\n{}", style.paint(Tone::Strong, "Remediation Queue"));
        for target in &report.remediation_queue {
            println!("  {} {target}", style.mark(Glyph::Ask));
        }
        println!(
            "  {}",
            style.paint(
                Tone::Dim,
                "Upgrade OpenSSH to 9.9+ (mlkem768x25519-sha256) or 9.0+ (sntrup761x25519-sha512@openssh.com)."
            )
        );
    }

    Ok(())
}

/// Files in `~/.ssh` that are not private keys and are conventionally
/// world-readable (0644), so they must not be reported or chmod-ed as keys.
fn is_private_key_candidate(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    !(path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pub"))
        || matches!(
            name,
            "known_hosts" | "known_hosts.old" | "config" | "authorized_keys" | "authorized_keys2"
        ))
}

/// True when group/other have any access bits set on `path`.
fn is_too_open(path: &Path) -> bool {
    fs::metadata(path)
        .map(|m| m.permissions().mode() & 0o077 != 0)
        .unwrap_or(false)
}

/// Automatically repair overly permissive permissions for bssh config dirs, database files, and SSH keys.
///
/// Only items that are actually group/other-accessible are changed (so a
/// stricter 0400 key is never loosened) and the returned count reflects real
/// repairs. Symlinks in `~/.ssh` are skipped so the fix can never chmod a
/// file outside that directory.
pub fn fix_permissions(config: &AppConfig) -> Result<usize> {
    let mut count = 0;

    let config_dir = dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("~/.config"))
        .join("bayesian-ssh");
    if is_too_open(&config_dir) {
        crate::config::enforce_secure_dir(&config_dir);
        count += 1;
    }

    if is_too_open(&config.database_path) {
        crate::config::enforce_secure_file(&config.database_path);
        count += 1;
    }

    if let Some(ssh_dir) = dirs::home_dir().map(|h| h.join(".ssh")) {
        if is_too_open(&ssh_dir) {
            crate::config::enforce_secure_dir(&ssh_dir);
            count += 1;
        }
        if let Ok(entries) = fs::read_dir(&ssh_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let is_regular_file = entry.file_type().is_ok_and(|t| t.is_file());
                if is_regular_file && is_private_key_candidate(&path) && is_too_open(&path) {
                    crate::config::enforce_secure_file(&path);
                    count += 1;
                }
            }
        }
    }

    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::{is_private_key_candidate, is_uri_only_target};
    use std::path::Path;

    #[test]
    fn public_ssh_files_are_not_key_candidates() {
        for name in [
            "id_ed25519.pub",
            "known_hosts",
            "known_hosts.old",
            "config",
            "authorized_keys",
        ] {
            assert!(!is_private_key_candidate(Path::new(name)), "{name}");
        }
        for name in ["id_ed25519", "id_rsa", "work_key", "deploy.pem"] {
            assert!(is_private_key_candidate(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn uri_only_targets_are_skipped_by_pqc_audit() {
        for target in [
            "pve://node01/lxc/104",
            "vsphere://vcenter/vm-12",
            "k8s://prod/default/pod-0",
            "docker://app",
            "ssm://i-0123456789abcdef0",
            "iap://proj/zone/vm",
        ] {
            assert!(is_uri_only_target(target), "{target}");
        }
        for host in ["web-prod.example.com", "10.0.1.5", "::1", "ssh://web01"] {
            assert!(!is_uri_only_target(host), "{host}");
        }
    }
}
