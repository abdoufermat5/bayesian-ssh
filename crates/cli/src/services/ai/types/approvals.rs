use super::{Analysis, ChangePlan, Decision, JailKind, Redaction, Scope, Tier, ToolCall, ToolName};
use crate::models::Connection;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::time::Duration;

// ---------------------------------------------------------------- approvals

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ApprovalSubject {
    /// A single call (e.g. `run` outside a plan).
    Call {
        call: ToolCall,
        analysis: Option<Analysis>,
    },
    /// A whole change plan; approval covers `plan_hash`.
    Plan {
        plan: ChangePlan,
        plan_hash: String,
        analyses: Vec<Option<Analysis>>,
    },
    /// `request_access`: wider scope for a while.
    Access {
        scope: Scope,
        reason: String,
        duration: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub request_id: String,
    pub run_id: String,
    /// MCP client name/version, self-reported.
    pub client: String,
    pub tier: Tier,
    pub subject: ApprovalSubject,
    /// RFC 3339.
    pub created_at: String,
    pub expires_at: String,
    /// Why the policy asks (`read: /opt/app/app.py is outside read_paths`), for single
    /// calls. Empty for plans and for requests written before it existed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ApprovalOutcome {
    Approved {
        by: String,
        channel: String,
        grant: Option<Grant>,
    },
    Denied {
        by: String,
        reason: Option<String>,
    },
    Expired,
}

/// Time-boxed permission that turns matching asks into allows (design 6.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    pub grant_id: String,
    pub run_id: Option<String>,
    pub tool: ToolName,
    /// Glob over host names.
    pub hosts: String,
    /// Optional glob over paths (edit_file) or service units (service).
    pub target: Option<String>,
    /// RFC 3339.
    pub expires_at: String,
}

#[async_trait]
pub trait ApprovalBroker: Send + Sync {
    /// Blocks until approved, denied or expired.
    async fn request(&self, req: ApprovalRequest) -> anyhow::Result<ApprovalOutcome>;
}

// ---------------------------------------------------------------- execution

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExecLimits {
    pub timeout: Duration,
    /// Per stream (stdout and stderr each).
    pub max_output_bytes: usize,
}

impl Default for ExecLimits {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(60),
            max_output_bytes: 256 * 1024,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecResult {
    pub stdout: String,
    pub stderr: String,
    /// None when killed by timeout.
    pub exit_code: Option<i32>,
    pub truncated: bool,
    pub timed_out: bool,
    pub duration_ms: u64,
}

/// How a command reaches the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecMode {
    /// As the connection's normal user and auth (delegation without host setup).
    Plain,
    /// Wrapped in the host's read-only jail, as the connection's normal user.
    Jailed(JailKind),
    /// Wrapped in the jail, as `bssh-agent`, via a certificate whose force-command is the
    /// jailed command. The agent principal's own file permissions then enforce the deny
    /// paths a Landlock jail cannot express.
    JailedAsAgent(JailKind),
    /// As `bssh-agent` with a short-lived certificate whose force-command is exactly this command.
    Certified,
}

impl ExecMode {
    /// Does this mode run the command inside the read-only jail?
    pub fn is_jailed(&self) -> bool {
        matches!(self, ExecMode::Jailed(_) | ExecMode::JailedAsAgent(_))
    }
}

#[async_trait]
pub trait Executor: Send + Sync {
    async fn exec(
        &self,
        conn: &Connection,
        command: &str,
        mode: ExecMode,
        limits: ExecLimits,
    ) -> anyhow::Result<ExecResult>;
}

// ---------------------------------------------------------------- audit

/// Everything that goes to the run's audit trail and the live view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum AiEvent {
    RunStarted {
        run_id: String,
        client: String,
        on_behalf_of: String,
        policy: String,
        policy_hash: String,
    },
    Call {
        call: ToolCall,
        decision: Decision,
    },
    Approval {
        request_id: String,
        run_id: String,
        outcome: ApprovalOutcome,
    },
    Result {
        run_id: String,
        call_id: String,
        exit_code: Option<i32>,
        output_sha256: String,
        redactions: Vec<Redaction>,
        /// Commands only. Absent from events written before it existed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u64>,
        /// Whether the command ran in the host's read-only jail.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        jailed: Option<bool>,
    },
    Change {
        run_id: String,
        change_id: String,
        plan_hash: String,
        applied: bool,
        undo_point: Option<String>,
    },
    /// The circuit breaker paused the run; tool calls are refused until it is resumed.
    Paused {
        run_id: String,
        reason: String,
    },
    /// A person (or the desktop app) cleared a circuit-breaker pause.
    Resumed {
        run_id: String,
        by: String,
    },
    RunEnded {
        run_id: String,
        reason: String,
    },
}

pub trait AuditSink: Send + Sync {
    fn record(&self, event: &AiEvent) -> anyhow::Result<()>;
}
