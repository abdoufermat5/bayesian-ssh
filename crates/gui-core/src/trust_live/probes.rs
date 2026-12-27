//! Pure parsers, local identity probes, Teams store inspection, and audit chain verification.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::Database;
use bayesian_ssh::services::agent;
use bayesian_ssh::services::ai::audit as ai_audit;
use bayesian_ssh::services::kerberos;
use bayesian_ssh::services::pqc::KexClassification;
use bayesian_ssh::services::pqc::signature::{
    ChainedAuditEntry, HybridVerifyingKey, verify_audit_chain as verify_pqc_chain,
};
use bayesian_ssh::services::security;
use bayesian_ssh::services::ssh_ca::OidcCaConfig;
use bayesian_ssh::services::teams::TeamsStore;
use bayesian_ssh::services::teams::session::{load_identity, local_teams};
use serde::Deserialize;

use super::{SshKeyDetail, TeamsVaultSnapshot};
use crate::app_core::PqcReadinessSummary;
use crate::events::PqcBadge;

const SUBPROCESS_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Deserialize)]
struct PqcAuditChainFile {
    verifying_key: HybridVerifyingKey,
    entries: Vec<ChainedAuditEntry>,
}

/// Structured result from probing local Kerberos tools and ticket cache.
pub(super) struct KerberosProbeResult {
    pub principal: Option<String>,
    pub valid: bool,
    pub detail: String,
    pub tools_available: bool,
    pub suggested_principal: Option<String>,
}

impl KerberosProbeResult {
    pub(super) fn failed(detail: impl Into<String>) -> Self {
        Self {
            principal: None,
            valid: false,
            detail: detail.into(),
            tools_available: false,
            suggested_principal: None,
        }
    }
}

/// Parses a host string or `ssh://user@host:port` URI into `(hostname, port)` for PQC probing.
pub fn parse_host_for_pqc_scan(raw_host: &str, default_port: u16) -> Option<(String, u16)> {
    let fallback_port = if default_port == 0 { 22 } else { default_port };
    let trimmed = raw_host.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_scheme = trimmed
        .strip_prefix("ssh://")
        .unwrap_or(trimmed)
        .split('/')
        .next()
        .unwrap_or("");
    let host_port = without_scheme
        .rsplit_once('@')
        .map_or(without_scheme, |(_, hp)| hp)
        .trim();
    if host_port.is_empty() {
        return None;
    }

    if let Some(rest) = host_port.strip_prefix('[') {
        let (addr, after) = rest.split_once(']')?;
        if addr.is_empty() {
            return None;
        }
        let port = after
            .strip_prefix(':')
            .and_then(|p| p.parse::<u16>().ok())
            .unwrap_or(fallback_port);
        return Some((addr.to_string(), port));
    }

    if let Some((host, port_str)) = host_port.rsplit_once(':')
        && !host.contains(':')
        && let Ok(port) = port_str.parse::<u16>()
        && !host.is_empty()
    {
        return Some((host.to_string(), port));
    }

    Some((host_port.to_string(), fallback_port))
}

/// Aggregates per-host PQC probe results into a [`PqcReadinessSummary`].
pub fn aggregate_pqc_summary(items: &[(String, PqcBadge)]) -> PqcReadinessSummary {
    let total_hosts = items.len();
    let mut pq_hosts = 0usize;
    let mut classical_hosts = 0usize;
    let mut remediation_targets = Vec::new();

    for (name, badge) in items {
        match badge {
            PqcBadge::PostQuantum { .. } => pq_hosts += 1,
            PqcBadge::Classical { .. } => {
                classical_hosts += 1;
                remediation_targets.push(name.clone());
            }
            PqcBadge::Unknown => {}
        }
    }

    let readiness_percent = if total_hosts == 0 {
        0.0
    } else {
        (pq_hosts as f32 / total_hosts as f32) * 100.0
    };

    PqcReadinessSummary {
        readiness_percent,
        pq_hosts,
        classical_hosts,
        total_hosts,
        remediation_targets,
    }
}

/// Parses `klist` stdout into `(principal, has_valid_krbtgt, summary_detail)`.
pub fn parse_klist_summary(output: &str) -> (Option<String>, bool, String) {
    let mut principal = None;
    let mut has_tgt = false;
    let mut expired = false;

    for line in output.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed
            .strip_prefix("Default principal:")
            .or_else(|| trimmed.strip_prefix("Principal:"))
        {
            let value = rest.trim();
            if !value.is_empty() {
                principal = Some(value.to_string());
            }
        }
        if trimmed.contains("krbtgt/") {
            has_tgt = true;
            if trimmed.to_ascii_lowercase().contains("expired") {
                expired = true;
            }
        }
    }

    match (&principal, has_tgt && !expired) {
        (Some(p), true) => (principal.clone(), true, format!("Valid TGT for {p}")),
        (Some(p), false) => (
            principal.clone(),
            false,
            format!("Ticket expired or missing krbtgt for {p}"),
        ),
        (None, _) => (None, false, "No active Kerberos ticket".to_string()),
    }
}

pub(super) fn map_kex_to_badge(kex: KexClassification) -> PqcBadge {
    match kex {
        KexClassification::PostQuantum { algorithm } => PqcBadge::PostQuantum { algorithm },
        KexClassification::Classical { algorithm } => PqcBadge::Classical { algorithm },
        KexClassification::Unknown => PqcBadge::Unknown,
    }
}

/// Resolves a live SSH agent socket from `SSH_AUTH_SOCK` or well-known local paths.
pub(super) fn resolve_ssh_agent_socket() -> Option<String> {
    if let Ok(sock) = std::env::var("SSH_AUTH_SOCK") {
        let trimmed = sock.trim();
        if !trimmed.is_empty() && agent::is_valid_socket(trimmed) {
            return Some(trimmed.to_string());
        }
    }
    agent::find_ssh_agent_socket()
}

pub(super) async fn probe_ssh_agent_keys(agent_socket: Option<&str>) -> Vec<String> {
    let mut command = tokio::process::Command::new("ssh-add");
    command.arg("-L");
    if let Some(sock) = agent_socket {
        command.env("SSH_AUTH_SOCK", sock);
    }
    let Ok(Ok(output)) = tokio::time::timeout(SUBPROCESS_TIMEOUT, command.output()).await else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("The agent has no identities"))
        .map(ToOwned::to_owned)
        .collect()
}

/// Scans `~/.ssh/*.pub` and returns sorted [`SshKeyDetail`] entries.
pub(super) fn scan_ssh_keys_detailed() -> Vec<SshKeyDetail> {
    let mut keys: Vec<SshKeyDetail> = security::scan_ssh_keys()
        .unwrap_or_default()
        .into_iter()
        .map(|k| SshKeyDetail {
            name: k.name,
            key_type: k.key_type,
            fingerprint: k.fingerprint,
            public_key: k.public_key,
            public_key_path: k.public_key_path,
            private_key_path: k.private_key_path,
            private_key_permission: k.private_key_permission,
            is_secure: k.is_secure,
        })
        .collect();
    keys.sort_by(|a, b| a.name.cmp(&b.name));
    keys
}

pub(super) fn probe_kerberos_status() -> KerberosProbeResult {
    let st = match kerberos::status() {
        Ok(st) => st,
        Err(err) => return KerberosProbeResult::failed(format!("Kerberos check failed: {err}")),
    };
    if !st.tools_available {
        return KerberosProbeResult {
            suggested_principal: st.suggested_principal,
            ..KerberosProbeResult::failed("Kerberos tools (klist/kinit) unavailable")
        };
    }
    let detail = if st.valid {
        match (&st.principal, st.seconds_remaining) {
            (Some(p), Some(rem)) if rem > 0 => format!("Valid TGT for {p} ({}m left)", rem / 60),
            (Some(p), _) => format!("Valid TGT for {p}"),
            (None, _) => "Valid Kerberos ticket".into(),
        }
    } else if st.has_ticket {
        "Kerberos ticket expired".into()
    } else if let Some(realm) = st.default_realm {
        format!("No active ticket (realm {realm})")
    } else {
        "No active Kerberos ticket".into()
    };
    KerberosProbeResult {
        principal: st.principal,
        valid: st.valid,
        detail,
        tools_available: true,
        suggested_principal: st.suggested_principal,
    }
}

fn config_root_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("bayesian-ssh")
}

pub(super) fn load_oidc_ca_config() -> Option<OidcCaConfig> {
    let raw = std::fs::read_to_string(config_root_dir().join("oidc-ca.json")).ok()?;
    serde_json::from_str(&raw).ok()
}

pub(super) fn inspect_oidc_ca_local() -> (bool, String, Option<String>) {
    let cfg = load_oidc_ca_config();
    let cert_found = dirs::home_dir()
        .map(|h| h.join(".ssh"))
        .and_then(|ssh_dir| find_bssh_ca_cert(&ssh_dir));
    match (cfg, cert_found) {
        (Some(c), Some(p)) => (
            true,
            format!("Configured ({}) — cert at {}", c.issuer_url, p.display()),
            None,
        ),
        (Some(c), None) => (
            true,
            format!("Configured ({}) — no cached ephemeral cert", c.issuer_url),
            None,
        ),
        (None, Some(p)) => (
            false,
            format!("Cached cert found at {} (no oidc-ca.json)", p.display()),
            None,
        ),
        (None, None) => (false, "OIDC SSH CA not configured".to_string(), None),
    }
}

fn find_bssh_ca_cert(ssh_dir: &Path) -> Option<PathBuf> {
    for entry in std::fs::read_dir(ssh_dir).ok()?.flatten() {
        let name = entry.file_name();
        let s = name.to_string_lossy();
        if s.starts_with("bssh-ca-") && s.ends_with(".pub") {
            return Some(entry.path());
        }
    }
    None
}

pub(super) fn find_local_ssh_pubkey() -> Option<String> {
    let ssh_dir = dirs::home_dir()?.join(".ssh");
    for candidate in ["id_ed25519.pub", "id_ecdsa.pub", "id_rsa.pub"] {
        if let Ok(content) = std::fs::read_to_string(ssh_dir.join(candidate)) {
            let trimmed = content.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

pub(super) fn count_shared_connections(db: &Database) -> usize {
    let Ok(sources) = local_teams(db) else {
        return 0;
    };
    sources
        .iter()
        .map(|(_, src)| {
            db.connections_for_source(src.id).map_or(0, |rows| {
                rows.iter().filter(|c| c.stale_since.is_none()).count()
            })
        })
        .sum()
}

pub(super) fn inspect_teams_local() -> TeamsVaultSnapshot {
    let Ok(cfg) = AppConfig::load(None) else {
        return TeamsVaultSnapshot {
            last_sync_status: "Unable to load bssh config".into(),
            ..Default::default()
        };
    };
    let Ok(db) = Database::new(&cfg) else {
        return TeamsVaultSnapshot {
            last_sync_status: "Unable to open local database".into(),
            ..Default::default()
        };
    };
    let store = TeamsStore::from_database(db);
    let identity = load_identity(store.database()).ok().flatten();
    let teams = store.list_teams().unwrap_or_default();
    let team_sources = local_teams(store.database()).unwrap_or_default();

    let configured = identity.is_some() || !teams.is_empty();
    let team_id = team_sources
        .first()
        .map(|(id, _)| *id)
        .or_else(|| teams.first().map(|t| t.team_id));
    let server_url = identity
        .as_ref()
        .map(|i| i.server_url.clone())
        .or_else(|| teams.first().map(|t| t.server_url.clone()));
    let team_name = team_sources
        .first()
        .map(|(_, src)| src.name.clone())
        .or_else(|| {
            teams
                .first()
                .map(|t| format!("team-{}", &t.team_id.to_string()[..8]))
        });
    let shared_count = count_shared_connections(store.database());
    let pending_edits: usize = teams
        .iter()
        .map(|t| store.outbox(t.team_id).map_or(0, |rows| rows.len()))
        .sum();
    let last_sync_status = if !configured {
        "Not configured".to_string()
    } else if pending_edits > 0 {
        format!("{pending_edits} queued vault edit(s) pending sync")
    } else {
        "Local E2E vault up to date".to_string()
    };

    TeamsVaultSnapshot {
        configured,
        team_id,
        team_name,
        server_url,
        unlocked: false,
        shared_count,
        pending_devices: Vec::new(),
        last_sync_status,
        audit_chain_valid: None,
        audit_chain_entries: 0,
        audit_chain_detail: String::new(),
    }
}

fn verify_pqc_audit_file(path: &Path) -> Result<(usize, Result<()>)> {
    let parsed: PqcAuditChainFile = serde_json::from_str(&std::fs::read_to_string(path)?)?;
    let count = parsed.entries.len();
    Ok((
        count,
        verify_pqc_chain(&parsed.entries, &parsed.verifying_key),
    ))
}

pub(super) fn run_local_audit_verification() -> (bool, usize, String) {
    let pqc_path = config_root_dir().join("pqc-audit-chain.json");
    if pqc_path.is_file() {
        return match verify_pqc_audit_file(&pqc_path) {
            Ok((n, Ok(()))) => (
                true,
                n,
                format!("PQC hybrid audit chain verified ({n} entries)"),
            ),
            Ok((n, Err(e))) => (false, n, format!("PQC hybrid audit chain INVALID: {e}")),
            Err(e) => (false, 0, format!("Failed to read PQC audit chain: {e}")),
        };
    }

    match AppConfig::load(None).and_then(|cfg| ai_audit::verify(&cfg)) {
        Ok(report) if report.ok => (
            true,
            report.entries as usize,
            format!(
                "Hash-chained audit log verified ({} entries)",
                report.entries
            ),
        ),
        Ok(report) => (
            false,
            report.entries as usize,
            format!(
                "Audit chain failed at seq {:?}: {}",
                report.first_bad,
                report.error.unwrap_or_else(|| "integrity error".into())
            ),
        ),
        Err(err) => (false, 0, format!("Audit verification failed: {err}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bayesian_ssh::services::pqc::signature::{AUDIT_GENESIS_HASH, HybridSigningKeypair};

    #[test]
    fn parses_host_uris_for_pqc_scan() {
        assert_eq!(
            parse_host_for_pqc_scan("prod-db-01.internal", 22),
            Some(("prod-db-01.internal".into(), 22))
        );
        assert_eq!(
            parse_host_for_pqc_scan("ssh://admin@bastion.example.com:2222", 22),
            Some(("bastion.example.com".into(), 2222))
        );
        assert_eq!(
            parse_host_for_pqc_scan("ops@10.0.0.5", 2200),
            Some(("10.0.0.5".into(), 2200))
        );
        assert_eq!(
            parse_host_for_pqc_scan("ssh://[::1]:2222", 22),
            Some(("::1".into(), 2222))
        );
        assert_eq!(parse_host_for_pqc_scan("   ", 22), None);
    }

    #[test]
    fn parses_klist_summary_active_and_missing() {
        let active = "Ticket cache: FILE:/tmp/krb5cc_1000\n\
                      Default principal: alice@CORP.EXAMPLE\n\n\
                      Valid starting     Expires            Service principal\n\
                      04/12/26 09:00:00  04/12/26 19:00:00  krbtgt/CORP.EXAMPLE@CORP.EXAMPLE\n";
        let (principal, valid, detail) = parse_klist_summary(active);
        assert_eq!(principal.as_deref(), Some("alice@CORP.EXAMPLE"));
        assert!(valid);
        assert!(detail.contains("alice@CORP.EXAMPLE"));

        let (p2, v2, _) = parse_klist_summary("klist: No credentials cache found");
        assert!(p2.is_none());
        assert!(!v2);
    }

    #[test]
    fn aggregates_pqc_summary_counts_and_remediation_targets() {
        let items = vec![
            (
                "edge-01".into(),
                PqcBadge::PostQuantum {
                    algorithm: "mlkem768x25519-sha256".into(),
                },
            ),
            (
                "legacy-01".into(),
                PqcBadge::Classical {
                    algorithm: "curve25519-sha256".into(),
                },
            ),
            ("offline-01".into(), PqcBadge::Unknown),
            (
                "edge-02".into(),
                PqcBadge::PostQuantum {
                    algorithm: "sntrup761x25519-sha512@openssh.com".into(),
                },
            ),
        ];
        let summary = aggregate_pqc_summary(&items);
        assert_eq!(summary.total_hosts, 4);
        assert_eq!(summary.pq_hosts, 2);
        assert_eq!(summary.classical_hosts, 1);
        assert!((summary.readiness_percent - 50.0).abs() < 0.01);
        assert_eq!(summary.remediation_targets, vec!["legacy-01".to_string()]);

        let empty = aggregate_pqc_summary(&[]);
        assert_eq!(empty.total_hosts, 0);
        assert_eq!(empty.readiness_percent, 0.0);
    }

    #[test]
    fn pqc_hybrid_audit_chain_verification_detects_tampering() {
        let kp = HybridSigningKeypair::generate();
        let e0 = ChainedAuditEntry::sign_entry(&kp, 0, AUDIT_GENESIS_HASH, b"connect".to_vec());
        let e1 = ChainedAuditEntry::sign_entry(&kp, 1, e0.entry_hash, b"approve".to_vec());
        assert!(verify_pqc_chain(&[e0.clone(), e1.clone()], &kp.verifying_key()).is_ok());

        let mut tampered = e1;
        tampered.payload = b"tampered".to_vec();
        assert!(verify_pqc_chain(&[e0, tampered], &kp.verifying_key()).is_err());
    }
}
