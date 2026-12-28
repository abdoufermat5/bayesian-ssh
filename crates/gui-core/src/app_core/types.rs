use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use bayesian_ssh::models::{ProviderMeta, Source};
use bayesian_ssh::services::inventory::discover::SourceTestResult;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::events::PqcBadge;

pub(super) type PendingPqcResult = Arc<Mutex<Option<(PqcReadinessSummary, Vec<(Uuid, PqcBadge)>)>>>;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConnectionInput {
    pub name: String,
    pub host: String,
    pub user: String,
    pub port: u16,
    pub key_path: Option<String>,
    pub bastion: Option<String>,
    pub bastion_user: Option<String>,
    pub tags: Vec<String>,
    pub forward_agent: bool,
    pub use_kerberos: bool,
    pub jump_via_hypervisor: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchHostOutput {
    pub host_name: String,
    pub success: bool,
    pub output: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionHistoryItem {
    pub id: Uuid,
    pub host: String,
    pub started_at: String,
    pub duration_secs: u64,
    pub exit_code: Option<i32>,
    pub recording_path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FleetItem {
    pub id: Uuid,
    pub name: String,
    pub host_uri: String,
    pub source_kind: String,
    pub pqc: PqcBadge,
    pub online: bool,
    pub latency_ms: Option<u32>,
    pub tags: Vec<String>,
    pub is_prod: bool,
    #[serde(default)]
    pub bastion: Option<String>,
    #[serde(default)]
    pub source_id: Option<Uuid>,
    #[serde(default)]
    pub source_name: Option<String>,
    #[serde(default)]
    pub console_uri: Option<String>,
    #[serde(default)]
    pub has_ssh_host: bool,
    #[serde(default)]
    pub provider_meta: Option<ProviderMeta>,
    #[serde(default)]
    pub local_overrides: Vec<String>,
    #[serde(default)]
    pub stale: bool,
}

/// Summary row for an inventory source with host counts and live sync status.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceSummaryItem {
    pub source: Source,
    pub host_count: usize,
    pub stale_count: usize,
    pub syncing: bool,
    pub refresh_interval_secs: u64,
}

/// Asynchronous completion messages emitted by background source operations.
#[derive(Debug, Clone)]
pub enum SourceAsyncUpdate {
    SyncFinished {
        source_id: Uuid,
        source_name: String,
        result: Result<String, String>,
    },
    TestFinished {
        result: SourceTestResult,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PqcReadinessSummary {
    pub readiness_percent: f32,
    pub pq_hosts: usize,
    pub classical_hosts: usize,
    pub total_hosts: usize,
    pub remediation_targets: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiProposalItem {
    pub id: Uuid,
    pub host: String,
    pub command: String,
    pub reason: String,
    pub diff_preview: String,
    pub risk_level: String,
    pub approved: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayEntry {
    pub id: Uuid,
    pub host: String,
    pub recorded_at: String,
    pub duration_secs: u64,
    pub pqc_signed: bool,
    pub preview_lines: Vec<String>,
    #[serde(default)]
    pub cast_path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunnelEntry {
    pub id: Uuid,
    pub name: String,
    pub spec: String,
    pub host: String,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetEntry {
    pub id: Uuid,
    pub name: String,
    pub command: String,
    pub risk: String,
    pub tags: Vec<String>,
}

/// Summary of an isolated Bayesian SSH environment/workspace stored under `environments/<name>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSummary {
    pub name: String,
    pub host_count: usize,
    pub is_active: bool,
}

/// Captures in-flight operations that could be affected when switching workspaces.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceSwitchImpact {
    pub active_broadcast: bool,
    pub active_pair_ops: bool,
    pub pending_ai_proposals: usize,
    pub active_remote_sessions: usize,
    pub active_tunnels: usize,
}

impl WorkspaceSwitchImpact {
    /// Returns `true` when switching should pause for explicit user confirmation.
    pub fn requires_confirmation(&self) -> bool {
        self.active_broadcast || self.active_pair_ops || self.pending_ai_proposals > 0
    }

    /// Human-readable bullet lines explaining what switching will disarm or clear.
    pub fn summary_reasons(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.active_broadcast {
            out.push("Multi-pane Broadcast will stop and re-lock prod targets".to_string());
        }
        if self.active_pair_ops {
            out.push("Pair Ops co-pilot write input will be revoked".to_string());
        }
        if self.pending_ai_proposals > 0 {
            out.push(format!(
                "{} pending AI Jail proposal(s) from this workspace will be cleared",
                self.pending_ai_proposals
            ));
        }
        if self.active_remote_sessions > 0 {
            out.push(format!(
                "{} live SSH session(s) stay open in background, tagged with their origin workspace",
                self.active_remote_sessions
            ));
        }
        out
    }
}
