use std::sync::Arc;

use bayesian_ssh::services::teams::crypto::DeviceKeys;
use uuid::Uuid;

use crate::app_core::PqcReadinessSummary;
use crate::events::{EventBus, PqcBadge};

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

pub(crate) struct TrustInner {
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
