//! Public types, runtime records, constants, and PTY bridge trait for the session AI agent.

use std::sync::{Arc, atomic::AtomicBool};
use std::time::Duration;

use anyhow::Result;
use bayesian_ssh::services::ai::synthesis::AgentMessage;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::osc::{CommandBlock, ShellRunState};

/// Maximum number of consecutive read-only steps executed automatically before pausing for review.
pub const MAX_AUTO_READONLY_STEPS: usize = 6;
/// Default wall-clock timeout while waiting for an executed terminal command to complete.
pub const DEFAULT_COMMAND_TIMEOUT_SECS: u64 = 30;

pub(super) const DELTA_EMIT_INTERVAL: Duration = Duration::from_millis(50);
pub(super) const DEFAULT_POLL_INTERVAL: Duration = Duration::from_millis(120);
pub(super) const DEFAULT_STABILITY_WINDOW: Duration = Duration::from_millis(1500);
pub(super) const MAX_CONTEXT_SNIPPET_CHARS: usize = 6_000;
pub(super) const MAX_STEP_OUTPUT_TAIL_CHARS: usize = 2_400;
pub(super) const MAX_TOOL_OUTPUT_CHARS: usize = 4_000;

/// Which terminal session executes commands proposed by the assistant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AgentTarget {
    #[default]
    CurrentSession,
    DedicatedAgentSession(Option<Uuid>),
}

/// Desired level of detail in assistant replies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ResponseVerbosity {
    #[default]
    Concise,
    Detailed,
}

impl ResponseVerbosity {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Concise => "Concise",
            Self::Detailed => "Detailed",
        }
    }
}

/// Quick contextual action triggered from the terminal UI or assistant drawer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum QuickAiAction {
    ExplainSelection,
    GenerateCommand,
    FixLastError,
    SummarizeLogs,
    #[default]
    Ask,
}

impl QuickAiAction {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::ExplainSelection => "Explain Selection",
            Self::GenerateCommand => "Generate Command",
            Self::FixLastError => "Fix Last Error",
            Self::SummarizeLogs => "Summarize Logs",
            Self::Ask => "Ask",
        }
    }

    pub(super) fn default_prompt(self) -> &'static str {
        match self {
            Self::ExplainSelection => {
                "Explain the selected terminal output and highlight anything actionable."
            }
            Self::GenerateCommand => "Suggest the safest shell command for the current context.",
            Self::FixLastError => "Diagnose the last failed command and suggest a safe fix.",
            Self::SummarizeLogs => {
                "Summarize the recent terminal logs, highlighting errors or anomalies."
            }
            Self::Ask => "Inspect the current terminal context and advise on next steps.",
        }
    }
}

/// Execution lifecycle state of a command proposed or run by the assistant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommandStepStatus {
    Running,
    Completed,
    Failed,
    WaitingApproval,
    Blocked,
    Cancelled,
    Paused,
    InteractiveWait,
}

impl CommandStepStatus {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
            Self::WaitingApproval => "Waiting Approval",
            Self::Blocked => "Blocked",
            Self::Cancelled => "Cancelled",
            Self::Paused => "Paused",
            Self::InteractiveWait => "Interactive Wait",
        }
    }
}

/// One timeline entry inside a session's assistant conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentEntryKind {
    UserPrompt {
        text: String,
        action: QuickAiAction,
    },
    AssistantText {
        text: String,
        reasoning: String,
        streaming: bool,
        offline: bool,
    },
    CommandStep {
        command: String,
        status: CommandStepStatus,
        exit_code: Option<i32>,
        output_tail: String,
        risk_tags: Vec<String>,
        risk_level: String,
    },
    Notice {
        text: String,
        is_warning: bool,
    },
}

/// Timestamp-ordered entry with a stable ID for UI rendering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentEntry {
    pub id: Uuid,
    pub kind: AgentEntryKind,
}

impl AgentEntry {
    #[must_use]
    pub fn new(kind: AgentEntryKind) -> Self {
        Self {
            id: Uuid::new_v4(),
            kind,
        }
    }
}

/// Command awaiting explicit human decision before execution (or insert-only when blocked).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingCommandApproval {
    pub id: Uuid,
    pub tool_call_id: String,
    pub command: String,
    pub editable_command: String,
    pub explanation: String,
    pub impact: String,
    pub rollback: String,
    pub risk_tags: Vec<String>,
    pub risk_level: String,
    /// `true` when `RiskTag::Destructive` is present or `DefaultPolicyEngine` returns `Deny`.
    /// NEVER auto-executed and NEVER offered one-click Execute (insert-only).
    pub is_destructive_or_denied: bool,
    pub reason: String,
}

/// Compact summary of what terminal context was captured and redacted for a turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentContextSummary {
    pub host_label: String,
    pub cwd: Option<String>,
    pub source: String,
    pub redacted_count: usize,
    pub shell_state: ShellRunState,
}

/// Pure, cloneable snapshot of one terminal session's assistant state.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionAgentState {
    pub session_id: Uuid,
    pub target: AgentTarget,
    pub verbosity: ResponseVerbosity,
    pub entries: Vec<AgentEntry>,
    pub history: Vec<AgentMessage>,
    pub busy: bool,
    pub paused_by_human: bool,
    pub consecutive_readonly_steps: usize,
    pub pending_approval: Option<PendingCommandApproval>,
    pub context_summary: Option<AgentContextSummary>,
    pub last_error: Option<String>,
    pub profile_override_id: Option<String>,
    pub model_override: Option<String>,
}

impl SessionAgentState {
    #[must_use]
    pub fn new(session_id: Uuid) -> Self {
        Self {
            session_id,
            target: AgentTarget::CurrentSession,
            verbosity: ResponseVerbosity::Concise,
            entries: Vec::new(),
            history: Vec::new(),
            busy: false,
            paused_by_human: false,
            consecutive_readonly_steps: 0,
            pending_approval: None,
            context_summary: None,
            last_error: None,
            profile_override_id: None,
            model_override: None,
        }
    }

    /// Returns the terminal session UUID that should receive executed commands.
    #[must_use]
    pub const fn effective_exec_session_id(&self) -> Uuid {
        match self.target {
            AgentTarget::CurrentSession => self.session_id,
            AgentTarget::DedicatedAgentSession(Some(dedicated)) => dedicated,
            AgentTarget::DedicatedAgentSession(None) => self.session_id,
        }
    }
}

/// Output of evaluating a proposed shell command against `ShellAnalyzer` + `DefaultPolicyEngine`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandEvaluation {
    pub command: String,
    pub is_read_only: bool,
    pub is_interactive: bool,
    pub auto_allowed: bool,
    pub is_destructive_or_denied: bool,
    pub risk_tags: Vec<String>,
    pub risk_level: String,
    pub impact: String,
    pub rollback: String,
    pub reason: String,
}

/// Result of sending a command to a terminal session and waiting for completion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandExecOutcome {
    pub status: CommandStepStatus,
    pub exit_code: Option<i32>,
    pub output_tail: String,
    pub timed_out: bool,
}

/// Decoupled PTY/OSC bridge so the agent runtime works with real `SessionManager` or fake test PTYs.
pub trait AgentHostBridge: Send + Sync {
    /// Sends a shell command to `session_id` (caller/bridge ensures trailing newline for execution).
    fn send_command(&self, session_id: Uuid, command: &str) -> Result<()>;
    /// Reads up to `max_lines` of recent visible output from `session_id`.
    fn read_tail(&self, session_id: Uuid, max_lines: usize) -> String;
    /// Reads the current OSC 133 shell state for `session_id`.
    fn read_osc_state(&self, session_id: Uuid) -> ShellRunState;
    /// Returns the count of completed OSC 133 command blocks on `session_id`.
    fn get_block_count(&self, session_id: Uuid) -> usize;
    /// Returns the latest completed OSC 133 command block on `session_id`, if any.
    fn get_last_block(&self, session_id: Uuid) -> Option<CommandBlock>;
}

/// Parameters required to start an assistant turn for a single terminal session.
#[derive(Debug, Clone)]
pub struct AgentTurnRequest {
    pub session_id: Uuid,
    pub prompt: String,
    pub action: QuickAiAction,
    pub host_label: String,
    pub cwd: Option<String>,
    pub selection: Option<String>,
    pub last_error_block: Option<CommandBlock>,
    pub visible_tail: String,
    pub shell_state: ShellRunState,
    pub vault_secrets: Vec<String>,
}

/// Internal runtime record held per session inside `AiControlPlane::agent_sessions`.
pub(crate) struct SessionAgentRuntime {
    pub(in crate::ai_control) state: SessionAgentState,
    pub(in crate::ai_control) cancel_flag: Arc<AtomicBool>,
    pub(super) turn_gen: u64,
    pub(super) bridge: Option<Arc<dyn AgentHostBridge>>,
    pub(super) vault_secrets: Vec<String>,
    pub(super) host_label: String,
    pub(super) pending_step_entry_id: Option<Uuid>,
}

impl SessionAgentRuntime {
    pub(super) fn new(session_id: Uuid) -> Self {
        Self {
            state: SessionAgentState::new(session_id),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            turn_gen: 0,
            bridge: None,
            vault_secrets: Vec::new(),
            host_label: String::new(),
            pending_step_entry_id: None,
        }
    }
}

/// Timing knobs for command completion polling (overridable in unit tests).
#[derive(Debug, Clone, Copy)]
pub(super) struct ExecTimings {
    pub(super) timeout: Duration,
    pub(super) poll_interval: Duration,
    pub(super) stability_window: Duration,
}

impl Default for ExecTimings {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(DEFAULT_COMMAND_TIMEOUT_SECS),
            poll_interval: DEFAULT_POLL_INTERVAL,
            stability_window: DEFAULT_STABILITY_WINDOW,
        }
    }
}
