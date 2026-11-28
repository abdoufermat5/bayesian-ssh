//! Serializable views and event payloads of the AI hub.

use std::collections::BTreeMap;

use bayesian_ssh::services::ai::types::{
    AiEvent, ApprovalRequest, ApprovalRules, Budgets, Grant, Policy, Profile, RedactRules, Scope,
};
use serde::{Deserialize, Serialize};

/// One event of a run with the order it arrived in and when.
#[derive(Debug, Clone, Serialize)]
pub struct StoredEvent {
    /// 1-based, per run. The frontend drops anything it has already seen.
    pub seq: u64,
    /// RFC 3339, when the desktop received it.
    pub at: String,
    pub event: AiEvent,
}

/// What the AI view shows for one run.
#[derive(Debug, Clone, Serialize)]
pub struct RunSummary {
    pub run_id: String,
    /// MCP client name and version, self-reported by the agent.
    pub client: String,
    pub policy: String,
    pub started_at: String,
    pub on_behalf_of: Option<String>,
    /// Tool calls seen since the desktop connected.
    pub calls: u32,
    pub denied: u32,
    pub pending: Vec<ApprovalRequest>,
    pub grants: Vec<Grant>,
    /// The run's socket is open: Stop and Decide work.
    pub connected: bool,
    /// Set by the run's `RunEnded` event.
    pub ended: Option<String>,
    /// The circuit breaker paused the run; the user can resume it.
    pub paused: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pause_reason: Option<String>,
}

/// Agent-to-human terminal handoff request pushed over the AI hub socket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoffRequest {
    pub id: String,
    pub run_id: String,
    pub agent: String,
    pub host: String,
    #[serde(default)]
    pub cwd: Option<String>,
    pub summary: String,
    #[serde(default)]
    pub suggested_command: Option<String>,
    pub created_at: String,
}

/// Desktop DTO for an AI policy (`config.ai.policies[name]`).
///
/// Mirrors `bayesian_ssh::services::ai::types::Policy` and carries
/// `allow_tunnels` with `#[serde(default)]` so the GUI compiles standalone
/// while supporting opt-in loopback ephemeral tunnels.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiPolicyDto {
    pub profile: Profile,
    pub scope: Scope,
    pub approval: ApprovalRules,
    pub read_paths: Vec<String>,
    pub deny_paths: Vec<String>,
    pub write_paths: Vec<String>,
    pub deny: Vec<String>,
    pub budgets: Budgets,
    pub redact: RedactRules,
    #[serde(default)]
    pub allow_tunnels: bool,
}

impl AiPolicyDto {
    pub fn from_policy(policy: &Policy, allow_tunnels_override: Option<bool>) -> Self {
        let mut dto = Self {
            profile: policy.profile.clone(),
            scope: policy.scope.clone(),
            approval: policy.approval.clone(),
            read_paths: policy.read_paths.clone(),
            deny_paths: policy.deny_paths.clone(),
            write_paths: policy.write_paths.clone(),
            deny: policy.deny.clone(),
            budgets: policy.budgets.clone(),
            redact: policy.redact.clone(),
            allow_tunnels: false,
        };
        if let Some(allow) = allow_tunnels_override {
            dto.allow_tunnels = allow;
        } else if let Ok(val) = serde_json::to_value(policy)
            && let Some(allow) = val.get("allow_tunnels").and_then(serde_json::Value::as_bool)
        {
            dto.allow_tunnels = allow;
        }
        dto
    }

    #[expect(
        clippy::field_reassign_with_default,
        reason = "keeps Policy fallback forward-compatible when crates/cli adds fields such as allow_tunnels"
    )]
    pub fn into_policy(self) -> Policy {
        serde_json::to_value(&self)
            .and_then(serde_json::from_value)
            .unwrap_or_else(|_| {
                let mut pol = Policy::default();
                pol.profile = self.profile;
                pol.scope = self.scope;
                pol.approval = self.approval;
                pol.read_paths = self.read_paths;
                pol.deny_paths = self.deny_paths;
                pol.write_paths = self.write_paths;
                pol.deny = self.deny;
                pol.budgets = self.budgets;
                pol.redact = self.redact;
                pol
            })
    }
}

/// One AI client's MCP configuration state on this machine.
#[derive(Debug, Clone, Serialize)]
pub struct AiClientStatus {
    pub id: String,
    pub label: String,
    pub config_path: String,
    pub present: bool,
    pub configured: bool,
}

/// Outcome of installing or removing `bssh` in an AI client's config.
#[derive(Debug, Serialize)]
pub struct AiClientInstallResult {
    pub report: String,
    pub settings: AiSettingsView,
}

/// `ai_settings`: full configurable view of `config.ai` plus defaults and client status.
#[derive(Debug, Serialize)]
pub struct AiSettingsView {
    pub policies: BTreeMap<String, AiPolicyDto>,
    pub record_output: bool,
    pub approval_timeout_secs: u64,
    pub trusted_tag_sources: Vec<String>,
    /// The `config.json` these policies were read from, so the page can name it.
    pub config_path: String,
    /// Validation warnings per policy name (e.g. empty scope or unknown fields).
    pub warnings: BTreeMap<String, Vec<String>>,
    /// Built-in defaults for `observe`, `operate`, `oncall`, and `yolo`.
    pub profile_defaults: BTreeMap<String, AiPolicyDto>,
    /// Configured inventory source names that may be marked as trusted tag sources.
    pub available_sources: Vec<String>,
    /// Supported AI clients and whether `bssh` is already configured in each.
    pub clients: Vec<AiClientStatus>,
}
