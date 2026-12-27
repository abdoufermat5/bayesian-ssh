//! Background interactive Trust Workbench actions: SSH key generation, agent
//! key loading, `ssh-copy-id`, Kerberos ticket acquisition/renewal, local
//! security audit execution, and private key permission remediation.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use bayesian_ssh::config::AppConfig;
use bayesian_ssh::models::Connection;
use bayesian_ssh::services::kerberos::{self, KerberosStatus};
use bayesian_ssh::services::security::{self, AuditReportDto};
use chrono::Utc;
use zeroize::Zeroizing;

use super::probes::resolve_ssh_agent_socket;
use super::{AuditFindingItem, SecurityAuditSnapshot, TrustWorkbenchState, trust_runtime};
use crate::events::ToastLevel;

const KEYGEN_TIMEOUT: Duration = Duration::from_secs(30);
const SSH_ADD_TIMEOUT: Duration = Duration::from_secs(10);
const SSH_COPY_ID_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_KEY_NAME_LEN: usize = 128;

/// Validates an SSH key filename so it cannot traverse directories or inject flags.
///
/// Only ASCII `[A-Za-z0-9._-]` characters are permitted; empty names, `.` / `..`,
/// embedded `..`, and leading `.` or `-` are rejected.
pub fn validate_ssh_key_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Key name cannot be empty".into());
    }
    if trimmed.len() > MAX_KEY_NAME_LEN {
        return Err(format!("Key name exceeds {MAX_KEY_NAME_LEN} characters"));
    }
    if trimmed == "." || trimmed == ".." || trimmed.contains("..") {
        return Err("Key name must not contain '..'".into());
    }
    if trimmed.starts_with('.') || trimmed.starts_with('-') {
        return Err("Key name must not start with '.' or '-'".into());
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err("Key name may only contain letters, digits, '.', '_', and '-'".into());
    }
    Ok(trimmed.to_string())
}

/// Maps a CLI [`AuditReportDto`] into a UI-ready [`SecurityAuditSnapshot`].
pub fn map_audit_report(report: AuditReportDto, timestamp: String) -> SecurityAuditSnapshot {
    SecurityAuditSnapshot {
        ran: true,
        score: report.score,
        grade: report.grade,
        rating: report.rating,
        critical: report.total_critical,
        warning: report.total_warning,
        info: report.total_info,
        findings: report
            .findings
            .into_iter()
            .map(|f| AuditFindingItem {
                severity: f.severity,
                title: f.title,
                description: f.description,
                remediation: f.remediation,
            })
            .collect(),
        last_run_at: Some(timestamp),
    }
}

/// Tightens permissions to `0600` (Unix) on every insecure private key path in `paths`.
#[cfg(unix)]
fn fix_key_paths_permissions(paths: &[PathBuf]) -> (usize, Vec<String>) {
    use std::os::unix::fs::PermissionsExt;

    let mut fixed = 0usize;
    let mut errors = Vec::new();
    for path in paths {
        let Ok(meta) = std::fs::metadata(path) else {
            errors.push(format!("Cannot inspect {}", path.display()));
            continue;
        };
        if !meta.is_file() || (meta.permissions().mode() & 0o077 == 0) {
            continue;
        }
        match std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)) {
            Ok(()) => fixed += 1,
            Err(err) => errors.push(format!("{}: {err}", path.display())),
        }
    }
    (fixed, errors)
}

#[cfg(not(unix))]
fn fix_key_paths_permissions(_paths: &[PathBuf]) -> (usize, Vec<String>) {
    (0, Vec::new())
}

/// Fixes permissions to `0600` on insecure private keys paired with `*.pub` inside `ssh_dir`.
pub fn fix_private_key_permissions_in_dir(ssh_dir: &Path) -> (usize, Vec<String>) {
    let Ok(entries) = std::fs::read_dir(ssh_dir) else {
        return (0, Vec::new());
    };
    let priv_paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|ext| ext == "pub"))
        .map(|p| p.with_extension(""))
        .filter(|p| p.is_file())
        .collect();
    fix_key_paths_permissions(&priv_paths)
}

fn ensure_ssh_dir() -> Result<PathBuf, String> {
    let ssh_dir = dirs::home_dir()
        .ok_or_else(|| "Could not resolve ~/.ssh directory".to_string())?
        .join(".ssh");
    if !ssh_dir.exists() {
        std::fs::create_dir_all(&ssh_dir).map_err(|e| format!("Failed to create ~/.ssh: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&ssh_dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    Ok(ssh_dir)
}

async fn run_subprocess(
    program: &str,
    args: &[String],
    envs: &[(&str, &str)],
    timeout: Duration,
    fallback_err: &str,
) -> Result<(), String> {
    let mut cmd = tokio::process::Command::new(program);
    cmd.stdin(Stdio::null())
        .args(args)
        .envs(envs.iter().copied());
    match tokio::time::timeout(timeout, cmd.output()).await {
        Ok(Ok(output)) if output.status.success() => Ok(()),
        Ok(Ok(output)) => {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            if !err.is_empty() {
                return Err(err);
            }
            let out = String::from_utf8_lossy(&output.stdout).trim().to_string();
            Err(if out.is_empty() {
                fallback_err.to_string()
            } else {
                out
            })
        }
        Ok(Err(err)) => Err(format!("Failed to invoke {program}: {err}")),
        Err(_) => Err(format!("{program} timed out")),
    }
}

impl TrustWorkbenchState {
    fn store_audit_report(&self, report: AuditReportDto) -> SecurityAuditSnapshot {
        let snapshot = map_audit_report(report, Utc::now().format("%H:%M:%S UTC").to_string());
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        guard.snapshot.audit = snapshot.clone();
        guard.bump();
        snapshot
    }

    fn finish_kerberos_op(
        &self,
        success_verb: &str,
        fail_prefix: &str,
        result: Result<Result<KerberosStatus, String>, tokio::task::JoinError>,
    ) {
        self.refresh_auth_status();
        match result {
            Ok(Ok(st)) => {
                let label = st.principal.unwrap_or_else(|| "active principal".into());
                self.emit_toast(
                    ToastLevel::Success,
                    format!("{success_verb} Kerberos ticket for {label}"),
                );
            }
            Ok(Err(err)) => self.emit_toast(ToastLevel::Error, format!("{fail_prefix}: {err}")),
            Err(_) => self.emit_toast(ToastLevel::Error, "Kerberos worker panicked".into()),
        }
    }

    /// Generates a new SSH keypair under `~/.ssh/<name>` (`ed25519` or 4096-bit `rsa`).
    pub fn generate_ssh_key(&self, name: String, key_type: String, comment: String) {
        let safe_name = match validate_ssh_key_name(&name) {
            Ok(valid) => valid,
            Err(err) => {
                return self.emit_toast(ToastLevel::Error, format!("Invalid SSH key name: {err}"));
            }
        };
        let normalized_type = key_type.trim().to_ascii_lowercase();
        if normalized_type != "ed25519" && normalized_type != "rsa" {
            return self.emit_toast(
                ToastLevel::Error,
                format!("Unsupported key type '{key_type}': expected ed25519 or rsa"),
            );
        }
        let clean_comment = comment.trim().replace('\0', "");
        let Some(rt) = trust_runtime() else { return };

        let state = self.clone();
        rt.spawn(async move {
            let ssh_dir = match ensure_ssh_dir() {
                Ok(dir) => dir,
                Err(err) => return state.emit_toast(ToastLevel::Error, err),
            };
            let target = ssh_dir.join(&safe_name);
            if target.exists() || ssh_dir.join(format!("{safe_name}.pub")).exists() {
                return state.emit_toast(
                    ToastLevel::Warning,
                    format!("SSH key '{safe_name}' already exists in ~/.ssh"),
                );
            }

            let mut args: Vec<String> = vec!["-t".into(), normalized_type.clone()];
            if normalized_type == "rsa" {
                args.extend(["-b".into(), "4096".into()]);
            }
            args.extend([
                "-N".into(),
                String::new(),
                "-C".into(),
                clean_comment,
                "-f".into(),
                target.to_string_lossy().into_owned(),
            ]);

            match run_subprocess(
                "ssh-keygen",
                &args,
                &[],
                KEYGEN_TIMEOUT,
                "ssh-keygen failed",
            )
            .await
            {
                Ok(()) => {
                    state.refresh_auth_status();
                    state.emit_toast(
                        ToastLevel::Success,
                        format!("Generated {normalized_type} SSH key '{safe_name}'"),
                    );
                }
                Err(detail) => {
                    state.emit_toast(ToastLevel::Error, format!("ssh-keygen failed: {detail}"))
                }
            }
        });
    }

    /// Loads `priv_key_path` into the active local `ssh-agent`.
    pub fn add_key_to_agent(&self, priv_key_path: String) {
        let trimmed = priv_key_path.trim().to_string();
        if trimmed.is_empty() || trimmed.starts_with('-') {
            return self.emit_toast(ToastLevel::Error, "Invalid private key path".into());
        }
        let Some(rt) = trust_runtime() else { return };
        let state = self.clone();
        rt.spawn(async move {
            if !Path::new(&trimmed).is_file() {
                return state.emit_toast(
                    ToastLevel::Error,
                    format!("Private key not found: {trimmed}"),
                );
            }
            let Some(sock) = tokio::task::spawn_blocking(resolve_ssh_agent_socket)
                .await
                .unwrap_or(None)
            else {
                return state.emit_toast(
                    ToastLevel::Warning,
                    "No running SSH agent socket found — start ssh-agent first".into(),
                );
            };
            let envs = [
                ("SSH_AUTH_SOCK", sock.as_str()),
                ("SSH_ASKPASS_REQUIRE", "never"),
            ];
            match run_subprocess(
                "ssh-add",
                std::slice::from_ref(&trimmed),
                &envs,
                SSH_ADD_TIMEOUT,
                "ssh-add failed (key may require an interactive passphrase)",
            )
            .await
            {
                Ok(()) => {
                    state.refresh_auth_status();
                    state.emit_toast(
                        ToastLevel::Success,
                        format!("Added key to SSH agent: {trimmed}"),
                    );
                }
                Err(detail) => {
                    state.emit_toast(ToastLevel::Error, format!("ssh-add failed: {detail}"))
                }
            }
        });
    }

    /// Installs `pub_key_path` on `conn` via non-interactive `ssh-copy-id`.
    pub fn copy_key_to_host(&self, pub_key_path: String, conn: Connection) {
        let trimmed_key = pub_key_path.trim().to_string();
        let user = conn.user.trim().to_string();
        let host = conn.host.trim().to_string();
        if trimmed_key.is_empty() || trimmed_key.starts_with('-') {
            return self.emit_toast(ToastLevel::Error, "Invalid public key path".into());
        }
        if user.is_empty() || host.is_empty() || user.starts_with('-') || host.starts_with('-') {
            return self.emit_toast(
                ToastLevel::Error,
                format!("Invalid target for '{}'", conn.name),
            );
        }
        let Some(rt) = trust_runtime() else { return };
        let state = self.clone();
        rt.spawn(async move {
            if !Path::new(&trimmed_key).is_file() {
                return state.emit_toast(
                    ToastLevel::Error,
                    format!("Public key not found: {trimmed_key}"),
                );
            }
            let port = if conn.port == 0 { 22 } else { conn.port };
            let target = format!("{user}@{host}");
            let args: Vec<String> = vec![
                "-i".into(),
                trimmed_key,
                "-p".into(),
                port.to_string(),
                "-o".into(),
                "BatchMode=yes".into(),
                "-o".into(),
                "ConnectTimeout=15".into(),
                target.clone(),
            ];
            match run_subprocess(
                "ssh-copy-id",
                &args,
                &[],
                SSH_COPY_ID_TIMEOUT,
                "ssh-copy-id failed in non-interactive BatchMode",
            )
            .await
            {
                Ok(()) => state.emit_toast(
                    ToastLevel::Success,
                    format!("Copied SSH key to {} ({target})", conn.name),
                ),
                Err(detail) => state.emit_toast(
                    ToastLevel::Error,
                    format!("ssh-copy-id to {} failed: {detail}", conn.name),
                ),
            }
        });
    }

    /// Acquires a fresh forwardable Kerberos TGT in the background without logging `password`.
    pub fn kerberos_acquire(&self, principal: String, password: String) {
        let secret_password = Zeroizing::new(password);
        if secret_password.trim().is_empty() {
            return self.emit_toast(ToastLevel::Warning, "Kerberos password is required".into());
        }
        let Some(rt) = trust_runtime() else { return };
        let state = self.clone();
        rt.spawn(async move {
            let principal_opt =
                (!principal.trim().is_empty()).then(|| principal.trim().to_string());
            let res = tokio::task::spawn_blocking(move || {
                let pass_arg = secret_password.as_str().to_owned();
                drop(secret_password);
                kerberos::acquire_ticket(principal_opt, pass_arg, Some(true), None, None, None)
            })
            .await;
            state.finish_kerberos_op("Acquired", "Kerberos kinit failed", res);
        });
    }

    /// Renews the active Kerberos ticket (`kinit -R`) in the background.
    pub fn kerberos_renew(&self) {
        let Some(rt) = trust_runtime() else { return };
        let state = self.clone();
        rt.spawn(async move {
            let res = tokio::task::spawn_blocking(|| kerberos::renew_ticket(None)).await;
            state.finish_kerberos_op("Renewed", "Kerberos renewal failed", res);
        });
    }

    /// Runs the local security audit against `config` and `connections` and updates the snapshot.
    pub fn run_security_audit(&self, config: AppConfig, connections: Vec<Connection>) {
        let Some(rt) = trust_runtime() else { return };
        let state = self.clone();
        rt.spawn(async move {
            let Ok(report) = tokio::task::spawn_blocking(move || {
                security::build_audit_report(&config, &connections)
            })
            .await
            else {
                return state
                    .emit_toast(ToastLevel::Error, "Security audit worker panicked".into());
            };
            let snap = state.store_audit_report(report);
            let level = if snap.critical > 0 {
                ToastLevel::Error
            } else if snap.warning > 0 {
                ToastLevel::Warning
            } else {
                ToastLevel::Success
            };
            state.emit_toast(
                level,
                format!(
                    "Security audit complete: grade {} ({}/100) — {} critical, {} warning, {} info",
                    snap.grade, snap.score, snap.critical, snap.warning, snap.info
                ),
            );
        });
    }

    /// Tightens insecure SSH private key permissions to `0600` (Unix), then refreshes auth & audit.
    pub fn fix_key_permissions(&self, config: AppConfig, connections: Vec<Connection>) {
        let Some(rt) = trust_runtime() else { return };
        let state = self.clone();
        rt.spawn(async move {
            let outcome = tokio::task::spawn_blocking(move || {
                let insecure: Vec<PathBuf> = security::scan_ssh_keys()?
                    .into_iter()
                    .filter(|k| !k.is_secure)
                    .filter_map(|k| k.private_key_path.map(PathBuf::from))
                    .collect();
                let (fixed, errors) = fix_key_paths_permissions(&insecure);
                Ok::<_, String>((
                    fixed,
                    errors,
                    security::build_audit_report(&config, &connections),
                ))
            })
            .await;

            match outcome {
                Ok(Ok((fixed, errors, report))) => {
                    state.store_audit_report(report);
                    state.refresh_auth_status();
                    if !errors.is_empty() {
                        state.emit_toast(
                            ToastLevel::Warning,
                            format!(
                                "Fixed {fixed} key(s), {} error(s): {}",
                                errors.len(),
                                errors[0]
                            ),
                        );
                    } else if fixed > 0 {
                        state.emit_toast(
                            ToastLevel::Success,
                            format!("Fixed permissions (0600) on {fixed} SSH private key(s)"),
                        );
                    } else {
                        state.emit_toast(
                            ToastLevel::Info,
                            "All SSH private key permissions are already secure".into(),
                        );
                    }
                }
                Ok(Err(err)) => {
                    state.emit_toast(ToastLevel::Error, format!("Failed to scan SSH keys: {err}"))
                }
                Err(_) => {
                    state.emit_toast(ToastLevel::Error, "Key permission worker panicked".into())
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bayesian_ssh::services::security::AuditFindingDto;

    #[test]
    fn validates_ssh_key_filenames() {
        assert_eq!(
            validate_ssh_key_name("id_ed25519").as_deref(),
            Ok("id_ed25519")
        );
        assert_eq!(
            validate_ssh_key_name("  prod-bastion_2026.key ").as_deref(),
            Ok("prod-bastion_2026.key")
        );
        for bad in [
            "", "   ", ".", "..", "../evil", "dir/key", "dir\\key", "a..b", ".hidden", "-flag",
            "bad key", "key;rm",
        ] {
            assert!(
                validate_ssh_key_name(bad).is_err(),
                "expected '{bad}' to be rejected"
            );
        }
        assert!(validate_ssh_key_name(&"a".repeat(MAX_KEY_NAME_LEN + 1)).is_err());
    }

    #[test]
    fn maps_audit_report_dto_to_snapshot() {
        let dto = AuditReportDto {
            score: 63,
            grade: "C".into(),
            rating: "NEEDS IMPROVEMENT".into(),
            findings: vec![
                AuditFindingDto {
                    severity: "critical".into(),
                    title: "HostKey Off".into(),
                    description: "Off.".into(),
                    remediation: "Enable.".into(),
                },
                AuditFindingDto {
                    severity: "warning".into(),
                    title: "Loose Key".into(),
                    description: "0644.".into(),
                    remediation: "chmod 600.".into(),
                },
                AuditFindingDto {
                    severity: "info".into(),
                    title: "Stale Host".into(),
                    description: ">90d.".into(),
                    remediation: "Prune.".into(),
                },
            ],
            total_critical: 1,
            total_warning: 1,
            total_info: 1,
        };
        let snap = map_audit_report(dto, "12:34:56 UTC".into());
        assert!(snap.ran);
        assert_eq!(
            (snap.score, snap.grade.as_str(), snap.rating.as_str()),
            (63, "C", "NEEDS IMPROVEMENT")
        );
        assert_eq!((snap.critical, snap.warning, snap.info), (1, 1, 1));
        assert_eq!(snap.findings.len(), 3);
        assert_eq!(snap.findings[0].severity, "critical");
        assert_eq!(snap.last_run_at.as_deref(), Some("12:34:56 UTC"));
    }

    #[test]
    fn fixes_insecure_private_key_permissions_in_temp_dir() {
        let dir = tempfile::tempdir().expect("tempdir");
        let loose = dir.path().join("id_loose");
        let tight = dir.path().join("id_tight");
        std::fs::write(dir.path().join("id_loose.pub"), "ssh-ed25519 AAAA t\n").expect("pub");
        std::fs::write(&loose, "mock-private-key").expect("priv");
        std::fs::write(dir.path().join("id_tight.pub"), "ssh-ed25519 AAAA t\n").expect("pub");
        std::fs::write(&tight, "mock-private-key").expect("priv");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o644))
                .expect("chmod");
            std::fs::set_permissions(&tight, std::fs::Permissions::from_mode(0o600))
                .expect("chmod");
        }

        let (fixed, errors) = fix_private_key_permissions_in_dir(dir.path());
        assert!(errors.is_empty(), "unexpected errors: {errors:?}");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fixed, 1);
            assert_eq!(
                std::fs::metadata(&loose).expect("m").permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                std::fs::metadata(&tight).expect("m").permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                fix_private_key_permissions_in_dir(dir.path()),
                (0, Vec::new())
            );
        }
        #[cfg(not(unix))]
        {
            assert_eq!(fixed, 0);
        }
    }
}
