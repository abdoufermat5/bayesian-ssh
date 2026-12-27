//! Live Trust Workbench backend for `bssh-gui-core`.
//!
//! Coordinates asynchronous PQC KEX fleet scanning, SSH agent / keypair /
//! Kerberos / OIDC ephemeral SSH CA identity management, security audits,
//! and E2E Teams vault unlock, sync, device approval, and audit verification
//! without blocking UI threads.

mod actions;
mod probes;
mod teams_bridge;

pub use actions::{fix_private_key_permissions_in_dir, map_audit_report, validate_ssh_key_name};
pub use probes::{aggregate_pqc_summary, parse_host_for_pqc_scan, parse_klist_summary};

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use bayesian_ssh::services::pqc::probe_host_kex;
use bayesian_ssh::services::ssh_ca::{build_authorize_url, generate_pkce, request_ephemeral_cert};
use bayesian_ssh::services::teams::crypto::DeviceKeys;
use chrono::Utc;
use rand::RngCore;
use rand::rngs::OsRng;
use tokio::sync::Semaphore;
use uuid::Uuid;

use self::probes::{
    KerberosProbeResult, find_local_ssh_pubkey, inspect_oidc_ca_local, inspect_teams_local,
    load_oidc_ca_config, map_kex_to_badge, probe_kerberos_status, probe_ssh_agent_keys,
    resolve_ssh_agent_socket, run_local_audit_verification, scan_ssh_keys_detailed,
};
use crate::app_core::PqcReadinessSummary;
use crate::events::{CoreEvent, EventBus, PqcBadge, ToastLevel};

const MAX_CONCURRENT_PQC_PROBES: usize = 8;
const PROBE_TIMEOUT: Duration = Duration::from_secs(4);

static TRUST_RUNTIME: OnceLock<Option<tokio::runtime::Runtime>> = OnceLock::new();

pub(super) fn trust_runtime() -> Option<&'static tokio::runtime::Runtime> {
    TRUST_RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .thread_name("bssh-trust-live")
                .build()
                .ok()
        })
        .as_ref()
}

/// Live progress of a concurrent SSH PQC KEX fleet scan.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PqcScanProgress {
    pub running: bool,
    pub completed: usize,
    pub total: usize,
    pub last_error: Option<String>,
    pub last_completed_at: Option<String>,
}

/// Detailed metadata for a local SSH keypair discovered under `~/.ssh/`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SshKeyDetail {
    pub name: String,
    pub key_type: String,
    pub fingerprint: String,
    pub public_key: String,
    pub public_key_path: String,
    pub private_key_path: Option<String>,
    pub private_key_permission: String,
    pub is_secure: bool,
}

/// Snapshot of local SSH agent, keypairs, Kerberos, and OIDC Ephemeral SSH CA identity state.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AuthIdentitySnapshot {
    pub ssh_agent_keys: Vec<String>,
    pub ssh_keys_detailed: Vec<SshKeyDetail>,
    pub agent_socket: Option<String>,
    pub kerberos_principal: Option<String>,
    pub kerberos_valid: bool,
    pub kerberos_detail: String,
    pub kerberos_tools_available: bool,
    pub kerberos_suggested_principal: Option<String>,
    pub oidc_ca_configured: bool,
    pub oidc_ca_status: String,
    pub oidc_cert_valid_until: Option<String>,
}

/// A single finding produced by the local security audit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditFindingItem {
    pub severity: String,
    pub title: String,
    pub description: String,
    pub remediation: String,
}

/// Snapshot of the latest local security audit report.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SecurityAuditSnapshot {
    pub ran: bool,
    pub score: i32,
    pub grade: String,
    pub rating: String,
    pub critical: usize,
    pub warning: usize,
    pub info: usize,
    pub findings: Vec<AuditFindingItem>,
    pub last_run_at: Option<String>,
}

/// A pending teammate device awaiting admin key approval in a Teams vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamsPendingDevice {
    pub device_id: Uuid,
    pub label: String,
    pub fingerprint: String,
    pub requested_at: String,
}

/// Snapshot of local Teams E2E vault configuration, sync status, and audit chain verification.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TeamsVaultSnapshot {
    pub configured: bool,
    pub team_id: Option<Uuid>,
    pub team_name: Option<String>,
    pub server_url: Option<String>,
    pub unlocked: bool,
    pub shared_count: usize,
    pub pending_devices: Vec<TeamsPendingDevice>,
    pub last_sync_status: String,
    pub audit_chain_valid: Option<bool>,
    pub audit_chain_entries: usize,
    pub audit_chain_detail: String,
}

/// Combined live Trust Workbench snapshot rendered by the UI.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrustSnapshot {
    pub scan: PqcScanProgress,
    pub auth: AuthIdentitySnapshot,
    pub teams: TeamsVaultSnapshot,
    pub audit: SecurityAuditSnapshot,
}

pub(super) struct TrustInner {
    pub(super) bus: EventBus,
    pub(super) snapshot: TrustSnapshot,
    pub(super) revision: u64,
    pub(super) unlocked_teams_key: Option<Arc<DeviceKeys>>,
}

impl TrustInner {
    pub(super) fn bump(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
}

/// Completion callback receiving the fleet PQC summary and per-host badges.
pub type PqcScanCallback = Arc<dyn Fn(PqcReadinessSummary, Vec<(Uuid, PqcBadge)>) + Send + Sync>;

/// Thread-safe handle driving live Trust Workbench background operations.
#[derive(Clone)]
pub struct TrustWorkbenchState {
    pub(super) inner: Arc<Mutex<TrustInner>>,
}

impl TrustWorkbenchState {
    pub fn new(bus: EventBus) -> Self {
        Self {
            inner: Arc::new(Mutex::new(TrustInner {
                bus,
                snapshot: TrustSnapshot::default(),
                revision: 0,
                unlocked_teams_key: None,
            })),
        }
    }

    /// Returns a cloned snapshot of all live Trust Workbench panels.
    pub fn snapshot(&self) -> TrustSnapshot {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .snapshot
            .clone()
    }

    /// Monotonic revision counter bumped on every snapshot mutation so UI can poll cleanly.
    pub fn revision(&self) -> u64 {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .revision
    }

    pub(super) fn emit_toast(&self, level: ToastLevel, message: String) {
        let bus = self
            .inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .bus
            .clone();
        bus.emit(CoreEvent::Toast { level, message });
    }

    /// Runs a bounded-concurrency (`8` workers) SSH KEX probe across `hosts`,
    /// updating [`PqcScanProgress`], emitting a completion toast, and invoking `on_complete`.
    pub fn start_pqc_fleet_scan(
        &self,
        hosts: Vec<(Uuid, String, String, u16)>,
        on_complete: PqcScanCallback,
    ) {
        let total = hosts.len();
        let bus = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if guard.snapshot.scan.running {
                return;
            }
            guard.snapshot.scan = PqcScanProgress {
                running: true,
                completed: 0,
                total,
                last_error: None,
                last_completed_at: guard.snapshot.scan.last_completed_at.clone(),
            };
            guard.bump();
            guard.bus.clone()
        };

        if total == 0 {
            let summary = aggregate_pqc_summary(&[]);
            self.finish_scan(None);
            on_complete(summary, Vec::new());
            bus.emit(CoreEvent::Toast {
                level: ToastLevel::Info,
                message: "PQC scan skipped: no fleet hosts configured".to_string(),
            });
            return;
        }

        let Some(rt) = trust_runtime() else {
            self.finish_scan(Some("Failed to initialize trust runtime".to_string()));
            return;
        };

        let state = self.clone();
        rt.spawn(async move {
            let sem = Arc::new(Semaphore::new(MAX_CONCURRENT_PQC_PROBES));
            let mut handles = Vec::with_capacity(total);

            for (id, name, raw_host, default_port) in hosts {
                let permit_sem = Arc::clone(&sem);
                let progress_state = state.clone();
                handles.push(tokio::spawn(async move {
                    let _permit = permit_sem.acquire_owned().await.ok();
                    let badge = match parse_host_for_pqc_scan(&raw_host, default_port) {
                        Some((host, port)) => {
                            let res = probe_host_kex(&host, port, PROBE_TIMEOUT).await;
                            if res.reachable {
                                map_kex_to_badge(res.best_kex)
                            } else {
                                PqcBadge::Unknown
                            }
                        }
                        None => PqcBadge::Unknown,
                    };
                    progress_state.increment_scan_completed();
                    (id, name, badge)
                }));
            }

            let mut summary_inputs = Vec::with_capacity(total);
            let mut per_host_badges = Vec::with_capacity(total);
            for h in handles {
                if let Ok((id, name, badge)) = h.await {
                    summary_inputs.push((name, badge.clone()));
                    per_host_badges.push((id, badge));
                }
            }

            let summary = aggregate_pqc_summary(&summary_inputs);
            state.finish_scan(None);
            on_complete(summary.clone(), per_host_badges);

            let level = if summary.classical_hosts == 0 && summary.pq_hosts > 0 {
                ToastLevel::Success
            } else {
                ToastLevel::Info
            };
            bus.emit(CoreEvent::Toast {
                level,
                message: format!(
                    "PQC scan finished: {}/{} PQ-ready ({:.0}%)",
                    summary.pq_hosts, summary.total_hosts, summary.readiness_percent
                ),
            });
        });
    }

    /// Inspects SSH agent keys, `~/.ssh` keypairs, Kerberos ticket state, and OIDC SSH CA config.
    pub fn refresh_auth_status(&self) {
        let Some(rt) = trust_runtime() else {
            return;
        };
        let state = self.clone();
        rt.spawn(async move {
            let agent_socket = tokio::task::spawn_blocking(resolve_ssh_agent_socket)
                .await
                .unwrap_or(None);
            let ssh_agent_keys = probe_ssh_agent_keys(agent_socket.as_deref()).await;
            let ssh_keys_detailed = tokio::task::spawn_blocking(scan_ssh_keys_detailed)
                .await
                .unwrap_or_default();
            let krb = tokio::task::spawn_blocking(probe_kerberos_status)
                .await
                .unwrap_or_else(|_| KerberosProbeResult::failed("Kerberos probe task failed"));
            let (oidc_ca_configured, oidc_ca_status, oidc_cert_valid_until) =
                tokio::task::spawn_blocking(inspect_oidc_ca_local)
                    .await
                    .unwrap_or_else(|_| (false, "OIDC CA inspection failed".to_string(), None));

            let mut guard = state.inner.lock().unwrap_or_else(|p| p.into_inner());
            guard.snapshot.auth = AuthIdentitySnapshot {
                ssh_agent_keys,
                ssh_keys_detailed,
                agent_socket,
                kerberos_principal: krb.principal,
                kerberos_valid: krb.valid,
                kerberos_detail: krb.detail,
                kerberos_tools_available: krb.tools_available,
                kerberos_suggested_principal: krb.suggested_principal,
                oidc_ca_configured,
                oidc_ca_status,
                oidc_cert_valid_until,
            };
            guard.bump();
        });
    }

    /// Runs the OIDC Ephemeral SSH CA certificate request flow or reports actionable setup status.
    pub fn request_oidc_cert(&self, host_hint: Option<String>) {
        let Some(rt) = trust_runtime() else {
            return;
        };
        let state = self.clone();
        rt.spawn(async move {
            let Some(cfg) = load_oidc_ca_config() else {
                let msg = "OIDC SSH CA not configured — add ~/.config/bayesian-ssh/oidc-ca.json";
                state.set_oidc_status(false, msg.to_string(), None, ToastLevel::Warning);
                return;
            };

            let token = std::env::var("BSSH_OIDC_TOKEN")
                .ok()
                .or_else(|| std::env::var("VAULT_TOKEN").ok())
                .filter(|t| !t.trim().is_empty());

            if let Some(auth_token) = token
                && let Some(pubkey) = find_local_ssh_pubkey()
            {
                let principals = cfg.principals.clone();
                match request_ephemeral_cert(&cfg, auth_token.trim(), &pubkey, &principals).await {
                    Ok(cert) => {
                        let valid_until = cert.valid_before.to_rfc3339();
                        let target = host_hint.as_deref().unwrap_or("fleet");
                        let msg = format!(
                            "Issued ephemeral SSH cert for {target} (valid until {valid_until})"
                        );
                        state.set_oidc_status(true, msg, Some(valid_until), ToastLevel::Success);
                        return;
                    }
                    Err(err) => {
                        let msg = format!("OIDC SSH CA issuance failed: {err}");
                        state.set_oidc_status(true, msg, None, ToastLevel::Error);
                        return;
                    }
                }
            }

            let pkce = generate_pkce();
            let mut state_bytes = [0u8; 16];
            OsRng.fill_bytes(&mut state_bytes);
            let csrf: String = state_bytes.iter().map(|b| format!("{b:02x}")).collect();
            let auth_url = build_authorize_url(&cfg, &pkce, &csrf);
            let target_suffix = host_hint
                .as_deref()
                .map(|h| format!(" for {h}"))
                .unwrap_or_default();
            let msg = format!(
                "OIDC PKCE flow prepared{target_suffix}; complete sign-in at {}",
                auth_url.chars().take(96).collect::<String>()
            );
            state.set_oidc_status(true, msg, None, ToastLevel::Info);
        });
    }

    /// Inspects local Teams vault configuration and local audit chain summary.
    pub fn refresh_teams_status(&self) {
        let Some(rt) = trust_runtime() else {
            return;
        };
        let state = self.clone();
        rt.spawn(async move {
            let next = tokio::task::spawn_blocking(inspect_teams_local)
                .await
                .unwrap_or_default();
            let mut guard = state.inner.lock().unwrap_or_else(|p| p.into_inner());
            let unlocked = guard.unlocked_teams_key.is_some();
            let prev = &guard.snapshot.teams;
            guard.snapshot.teams = TeamsVaultSnapshot {
                unlocked,
                pending_devices: if unlocked {
                    prev.pending_devices.clone()
                } else {
                    Vec::new()
                },
                audit_chain_valid: next.audit_chain_valid.or(prev.audit_chain_valid),
                audit_chain_entries: next.audit_chain_entries.max(prev.audit_chain_entries),
                audit_chain_detail: if next.audit_chain_detail.is_empty() {
                    prev.audit_chain_detail.clone()
                } else {
                    next.audit_chain_detail
                },
                ..next
            };
            guard.bump();
        });
    }

    /// Verifies the local PQC hybrid audit chain or hash-chained AI audit log.
    pub fn verify_audit_chain(&self) {
        let Some(rt) = trust_runtime() else {
            return;
        };
        let state = self.clone();
        rt.spawn(async move {
            let (valid, entries, detail) =
                tokio::task::spawn_blocking(run_local_audit_verification)
                    .await
                    .unwrap_or_else(|_| {
                        (false, 0, "Audit verification worker panicked".to_string())
                    });
            let bus = {
                let mut guard = state.inner.lock().unwrap_or_else(|p| p.into_inner());
                guard.snapshot.teams.audit_chain_valid = Some(valid);
                guard.snapshot.teams.audit_chain_entries = entries;
                guard.snapshot.teams.audit_chain_detail = detail.clone();
                guard.bump();
                guard.bus.clone()
            };
            bus.emit(CoreEvent::Toast {
                level: if valid {
                    ToastLevel::Success
                } else {
                    ToastLevel::Error
                },
                message: detail,
            });
        });
    }

    fn increment_scan_completed(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        guard.snapshot.scan.completed += 1;
        guard.bump();
    }

    fn finish_scan(&self, error: Option<String>) {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        guard.snapshot.scan.running = false;
        guard.snapshot.scan.last_error = error;
        guard.snapshot.scan.last_completed_at = Some(Utc::now().format("%H:%M:%S UTC").to_string());
        guard.bump();
    }

    fn set_oidc_status(
        &self,
        configured: bool,
        status: String,
        valid_until: Option<String>,
        level: ToastLevel,
    ) {
        let bus = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            guard.snapshot.auth.oidc_ca_configured = configured;
            guard.snapshot.auth.oidc_ca_status = status.clone();
            if valid_until.is_some() {
                guard.snapshot.auth.oidc_cert_valid_until = valid_until;
            }
            guard.bump();
            guard.bus.clone()
        };
        bus.emit(CoreEvent::Toast {
            level,
            message: status,
        });
    }
}
