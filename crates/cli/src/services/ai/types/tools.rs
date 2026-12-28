use super::{Analysis, Decision, HostFacts, Policy};
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------- tool calls

/// Tool names, stable on the wire (MCP) and in the audit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolName {
    ListHosts,
    HostInfo,
    Observe,
    ReadFile,
    SearchLogs,
    RunReadonly,
    RunMany,
    ProposeChange,
    ApplyChange,
    EditFile,
    Service,
    Run,
    Undo,
    Status,
    RequestAccess,
    /// Collect the result of a call that returned `{status: "pending"}`.
    WaitApproval,
    /// Hand off an investigation to the human operator in the Desktop Console.
    HandoffSession,
    /// Download a remote file into the run's artifact directory (hard 25 MiB cap).
    FetchArtifact,
    /// Upload a local file to a remote host (backed up for undo).
    PushFile,
    /// Open an ephemeral loopback-only local port forward.
    OpenTunnel,
    /// Close an active ephemeral tunnel opened during this run.
    CloseTunnel,
    /// List saved operator snippets read-only (with secrets redacted).
    ListSnippets,
    /// List scheduled jobs read-only (with secrets redacted).
    ScheduleList,
    /// Get full details and upcoming runs for one scheduled job read-only.
    ScheduleGet,
    /// List execution history and per-target logs for scheduled jobs read-only.
    ScheduleHistory,
    /// Create a new scheduled job (rejects raw webhook URLs).
    ScheduleCreate,
    /// Enable or disable a scheduled job.
    ScheduleToggle,
    /// Trigger a scheduled job immediately or simulate via dry_run.
    ScheduleTrigger,
}

impl ToolName {
    pub fn is_write(self) -> bool {
        matches!(
            self,
            Self::ProposeChange
                | Self::ApplyChange
                | Self::EditFile
                | Self::Service
                | Self::Run
                | Self::Undo
                | Self::PushFile
                | Self::ScheduleCreate
                | Self::ScheduleToggle
                | Self::ScheduleTrigger
        )
    }

    pub fn is_tunnel(self) -> bool {
        matches!(self, Self::OpenTunnel | Self::CloseTunnel)
    }
}

/// One call the agent made, as the policy engine and the audit see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    pub run_id: String,
    pub call_id: String,
    pub tool: ToolName,
    pub host: Option<String>,
    /// Shell command when the tool runs one (`run`, `run_readonly`, plan steps).
    pub command: Option<String>,
    /// File path for `read_file` / `edit_file`.
    pub path: Option<String>,
    /// Raw arguments as the agent sent them.
    pub args: serde_json::Value,
}

pub trait PolicyEngine: Send + Sync {
    fn decide(
        &self,
        policy: &Policy,
        call: &ToolCall,
        analysis: Option<&Analysis>,
        host: &HostFacts,
    ) -> Decision;
}

// ---------------------------------------------------------------- change plans

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepAction {
    Run { command: String },
    EditFile { path: String, patch: String },
    Service { unit: String, action: ServiceAction },
    Undo { step: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceAction {
    Start,
    Stop,
    Restart,
    Reload,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    /// `step-1`, `step-2`... assigned by `propose_change`.
    pub id: String,
    pub host: Option<String>,
    pub action: StepAction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangePlan {
    pub change_id: String,
    pub run_id: String,
    pub title: String,
    /// Written by the agent. Shown labelled "the agent says".
    pub reason: String,
    pub steps: Vec<Step>,
    pub verify: Vec<Step>,
    pub rollback: Vec<Step>,
}

impl ChangePlan {
    /// SHA-256 hex over the canonical JSON of title, steps, verify and rollback.
    /// Approvals sign this hash; `apply_change` refuses a plan whose hash changed.
    pub fn hash(&self) -> String {
        use sha2::{Digest, Sha256};
        let canon = serde_json::json!({
            "title": self.title, "steps": self.steps, "verify": self.verify, "rollback": self.rollback,
        });
        Sha256::digest(canon.to_string().as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}
