//! Session-isolated AI terminal assistant & safe command-agent runtime.
//!
//! Coordinates streaming LLM tool-calling loops with:
//! - Strict per-session state isolation (`HashMap<Uuid, SessionAgentRuntime>`)
//! - Pre-dispatch secret redaction (vault secrets + active BYOK key + infra patterns)
//! - Real `ShellAnalyzer` + `DefaultPolicyEngine` command risk gating
//! - Hard blocks on `Destructive` / `Decision::Deny` commands (insert-only, never executed)
//! - Automatic read-only command execution capped at [`MAX_AUTO_READONLY_STEPS`] (6)
//! - Human-priority pause when the operator types into the targeted terminal
//! - Warp-style approval, edit-with-re-evaluation, and "Reframe" feedback loops
//! - Clean Markdown export of any session's assistant thread

use std::collections::HashMap;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use bayesian_ssh::services::ai::analyzer::ShellAnalyzer;
use bayesian_ssh::services::ai::policy::{self as ai_policy, DefaultPolicyEngine};
use bayesian_ssh::services::ai::store::AiStore;
use bayesian_ssh::services::ai::synthesis::{
    AgentMessage, AgentRole, AgentStreamEvent, AgentToolCall, AgentToolSpec, CommandSynthRequest,
    CompletionOptions, ErrorDiagnosisRequest, LlmBackend, backend_display_label,
    diagnose_offline_heuristics, extract_json_object, redact_for_llm, stream_chat_with_tools,
    strip_ansi_escapes, synthesize_command_offline,
};
use bayesian_ssh::services::ai::types::{
    Analyzer, Decision, HostFacts, Policy, PolicyEngine, Profile, RiskTag, ToolCall, ToolName,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use super::format::risk_tag_label;
use super::llm::format_profile_label;
use super::{AiControlPlane, run_control_io_value};
use crate::events::CoreEvent;
use crate::osc::{CommandBlock, ShellRunState, is_likely_interactive_command};

/// Maximum number of consecutive read-only steps executed automatically before pausing for review.
pub const MAX_AUTO_READONLY_STEPS: usize = 6;
/// Default wall-clock timeout while waiting for an executed terminal command to complete.
pub const DEFAULT_COMMAND_TIMEOUT_SECS: u64 = 30;

const DELTA_EMIT_INTERVAL: Duration = Duration::from_millis(50);
const DEFAULT_POLL_INTERVAL: Duration = Duration::from_millis(120);
const DEFAULT_STABILITY_WINDOW: Duration = Duration::from_millis(1500);
const MAX_CONTEXT_SNIPPET_CHARS: usize = 6_000;
const MAX_STEP_OUTPUT_TAIL_CHARS: usize = 2_400;
const MAX_TOOL_OUTPUT_CHARS: usize = 4_000;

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

    fn default_prompt(self) -> &'static str {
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
    pub(super) state: SessionAgentState,
    pub(super) cancel_flag: Arc<AtomicBool>,
    pub(super) turn_gen: u64,
    pub(super) bridge: Option<Arc<dyn AgentHostBridge>>,
    pub(super) vault_secrets: Vec<String>,
    pub(super) host_label: String,
    pub(super) pending_step_entry_id: Option<Uuid>,
}

impl SessionAgentRuntime {
    fn new(session_id: Uuid) -> Self {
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
struct ExecTimings {
    timeout: Duration,
    poll_interval: Duration,
    stability_window: Duration,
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

/// Evaluates `cmd` using `ShellAnalyzer` + `DefaultPolicyEngine` + interactive heuristic.
///
/// - `auto_allowed = analysis.is_read_only() && !denied && !is_likely_interactive_command(cmd)`
/// - `is_destructive_or_denied = analysis.tags.contains(&RiskTag::Destructive) || denied`
#[must_use]
pub fn evaluate_agent_command(cmd: &str, policy: &Policy) -> CommandEvaluation {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return CommandEvaluation {
            command: String::new(),
            is_read_only: false,
            is_interactive: false,
            auto_allowed: false,
            is_destructive_or_denied: true,
            risk_tags: vec!["unknown".to_string()],
            risk_level: "high".to_string(),
            impact: "Empty command cannot be executed.".to_string(),
            rollback: "No rollback needed.".to_string(),
            reason: "Empty command".to_string(),
        };
    }

    let analyzer = ShellAnalyzer::new();
    let analysis = analyzer.analyze(trimmed);
    let is_interactive = is_likely_interactive_command(trimmed);
    let is_read_only = analysis.is_read_only();

    let decision = match AiStore::open_in_memory() {
        Ok(store) => {
            let engine = DefaultPolicyEngine::new(Arc::new(store));
            let tool = if is_read_only {
                ToolName::RunReadonly
            } else {
                ToolName::Run
            };
            let call = ToolCall {
                run_id: "gui-agent".to_string(),
                call_id: Uuid::new_v4().to_string(),
                tool,
                host: Some("session-host".to_string()),
                command: Some(trimmed.to_string()),
                path: None,
                args: json!({ "command": trimmed }),
            };
            let host = HostFacts {
                name: "session-host".to_string(),
                ..HostFacts::default()
            };
            let mut eval_policy = policy.clone();
            if eval_policy.scope.hosts.is_empty() && eval_policy.scope.tags.is_empty() {
                eval_policy.scope.hosts.push("*".to_string());
            } else if !eval_policy.scope.hosts.iter().any(|h| h == "*") {
                eval_policy.scope.hosts.push("session-host".to_string());
            }
            engine.decide(&eval_policy, &call, Some(&analysis), &host)
        }
        Err(err) => Decision::Deny {
            reason: format!("policy engine unavailable: {err}"),
        },
    };

    let denied = matches!(decision, Decision::Deny { .. });
    let has_destructive = analysis.tags.contains(&RiskTag::Destructive);
    let is_destructive_or_denied = has_destructive || denied;
    let auto_allowed = is_read_only && !denied && !is_interactive;

    let risk_tags: Vec<String> = analysis
        .tags
        .iter()
        .map(|t| risk_tag_label(*t).to_string())
        .collect();

    let risk_level = if is_destructive_or_denied
        || analysis.tags.contains(&RiskTag::Privilege)
        || analysis.tags.contains(&RiskTag::ExfilRisk)
    {
        "high".to_string()
    } else if analysis.tags.contains(&RiskTag::Write)
        || analysis.tags.contains(&RiskTag::ServiceChange)
        || analysis.tags.contains(&RiskTag::Network)
        || analysis.tags.contains(&RiskTag::Unknown)
        || is_interactive
    {
        "medium".to_string()
    } else {
        "low".to_string()
    };

    let (impact, rollback) = impact_and_rollback_hints(&analysis.tags, is_interactive);

    let base_reason = match decision {
        Decision::Allow { reason } => reason,
        Decision::Ask { reason, .. } => reason,
        Decision::Deny { reason } => reason,
    };
    let reason = if has_destructive && !denied {
        format!("Destructive command blocked from execution: {base_reason}")
    } else if is_interactive && is_read_only && !denied {
        "Interactive command requires direct terminal input; will not auto-execute.".to_string()
    } else {
        base_reason
    };

    CommandEvaluation {
        command: trimmed.to_string(),
        is_read_only,
        is_interactive,
        auto_allowed,
        is_destructive_or_denied,
        risk_tags,
        risk_level,
        impact,
        rollback,
        reason,
    }
}

fn impact_and_rollback_hints(
    tags: &std::collections::BTreeSet<RiskTag>,
    is_interactive: bool,
) -> (String, String) {
    if tags.contains(&RiskTag::Destructive) {
        (
            "Permanently deletes, overwrites, or disrupts data or system state.".to_string(),
            "No automatic rollback — restore from backup or snapshot.".to_string(),
        )
    } else if tags.contains(&RiskTag::Privilege) {
        (
            "Runs with elevated privileges (sudo/su/root) affecting system-wide state.".to_string(),
            "Reverse the privileged operation manually or restore modified system files."
                .to_string(),
        )
    } else if tags.contains(&RiskTag::ExfilRisk) {
        (
            "Transfers data or accesses sensitive credentials or remote endpoints.".to_string(),
            "Rotate any exposed credentials and revoke unintended remote uploads.".to_string(),
        )
    } else if tags.contains(&RiskTag::ServiceChange) {
        (
            "Starts, stops, reloads, or reconfigures a system service or container.".to_string(),
            "Restore the previous unit or container state (e.g. systemctl restart/revert)."
                .to_string(),
        )
    } else if tags.contains(&RiskTag::Write) {
        (
            "Modifies files, packages, or configuration on the host.".to_string(),
            "Revert modified files from backup/git or undo the file/package change.".to_string(),
        )
    } else if tags.contains(&RiskTag::Network) {
        (
            "Opens network connections or alters routing/firewall state.".to_string(),
            "Close the connection or restore the prior network/firewall configuration.".to_string(),
        )
    } else if tags.contains(&RiskTag::Unknown) {
        (
            "Shell command could not be statically proven read-only.".to_string(),
            "Inspect command effects manually and revert any unintended changes.".to_string(),
        )
    } else if is_interactive {
        (
            "Starts an interactive terminal program awaiting keyboard input.".to_string(),
            "Exit the interactive program (e.g. q or Ctrl+C).".to_string(),
        )
    } else {
        (
            "Read-only inspection; makes no changes to the host.".to_string(),
            "No rollback needed (read-only).".to_string(),
        )
    }
}

/// Builds a redacted terminal-context prompt and summary for an assistant turn.
///
/// Always runs `redact_for_llm()` on every piece of user/terminal text using both
/// `vault_secrets` and `extra_api_key` (the active BYOK key, if any).
#[expect(
    clippy::too_many_arguments,
    reason = "Public contract signature shared across parallel agents"
)]
#[must_use]
pub fn build_agent_context_prompt(
    host_label: &str,
    cwd: Option<&str>,
    selection: Option<&str>,
    last_error_block: Option<&CommandBlock>,
    visible_tail: &str,
    shell_state: ShellRunState,
    vault_secrets: &[String],
    extra_api_key: Option<&str>,
) -> (String, AgentContextSummary) {
    let secrets = collect_secrets(vault_secrets, extra_api_key);
    let mut redacted_count = 0usize;

    let clean_host = redact_clean(host_label, &secrets, &mut redacted_count);
    let clean_cwd = cwd
        .filter(|c| !c.trim().is_empty())
        .map(|c| redact_clean(c, &secrets, &mut redacted_count));

    let clean_selection = selection
        .filter(|s| !s.trim().is_empty())
        .map(|s| redact_clean(s, &secrets, &mut redacted_count));

    let tail_80 = last_n_lines(visible_tail, 80);
    let clean_tail = if tail_80.trim().is_empty() {
        String::new()
    } else {
        redact_clean(&tail_80, &secrets, &mut redacted_count)
    };

    let mut sections = Vec::new();
    sections.push(format!(
        "Terminal Context:\n- Host: {}\n- CWD: {}\n- Shell state: {:?}",
        if clean_host.is_empty() {
            "local"
        } else {
            &clean_host
        },
        clean_cwd.as_deref().unwrap_or("unknown"),
        shell_state
    ));

    let source = if let Some(sel) = clean_selection {
        sections.push(format!(
            "Selected terminal text:\n```\n{}\n```",
            truncate_tail_chars(&sel, MAX_CONTEXT_SNIPPET_CHARS)
        ));
        if let Some(block) = last_error_block
            && block.exit_code.is_some_and(|code| code != 0)
        {
            let err_cmd = redact_clean(&block.command, &secrets, &mut redacted_count);
            sections.push(format!(
                "Last failed command: `{}` (exit {})",
                err_cmd,
                block.exit_code.unwrap_or(-1)
            ));
        }
        if !clean_tail.is_empty() {
            let short_tail = last_n_lines(&clean_tail, 20);
            sections.push(format!(
                "Recent terminal tail:\n```\n{}\n```",
                truncate_tail_chars(&short_tail, 2_000)
            ));
        }
        "selection".to_string()
    } else if let Some(block) = last_error_block
        && block.exit_code.is_some_and(|code| code != 0)
    {
        let err_cmd = redact_clean(&block.command, &secrets, &mut redacted_count);
        let err_out = redact_clean(&block.output_tail, &secrets, &mut redacted_count);
        sections.push(format!(
            "Last OSC 133 failed command:\n- Command: `{}`\n- Exit code: {}\n- Output:\n```\n{}\n```",
            err_cmd,
            block.exit_code.unwrap_or(-1),
            truncate_tail_chars(&err_out, MAX_CONTEXT_SNIPPET_CHARS)
        ));
        if !clean_tail.is_empty() {
            let short_tail = last_n_lines(&clean_tail, 25);
            sections.push(format!(
                "Recent visible terminal tail:\n```\n{}\n```",
                truncate_tail_chars(&short_tail, 2_000)
            ));
        }
        "OSC 133 error".to_string()
    } else if !clean_tail.is_empty() {
        let line_count = clean_tail.lines().count().min(80);
        sections.push(format!(
            "Visible terminal tail (last {line_count} lines):\n```\n{}\n```",
            truncate_tail_chars(&clean_tail, MAX_CONTEXT_SNIPPET_CHARS)
        ));
        format!("tail {line_count} lines")
    } else {
        "empty terminal".to_string()
    };

    let summary = AgentContextSummary {
        host_label: clean_host,
        cwd: clean_cwd,
        source,
        redacted_count,
        shell_state,
    };

    (sections.join("\n\n"), summary)
}

/// Builds the assistant system prompt tailored to the chosen verbosity and active policy profile.
#[must_use]
pub fn build_agent_system_prompt(verbosity: ResponseVerbosity, policy_profile: &str) -> String {
    let style = match verbosity {
        ResponseVerbosity::Concise => {
            "Keep replies crisp and scannable (max ~8 short lines unless logs require detail)."
        }
        ResponseVerbosity::Detailed => {
            "Include root-cause reasoning, trade-offs, verification checks, and caveats."
        }
    };

    format!(
        "You are Bayesian SSH's embedded terminal assistant (active safety policy: '{policy_profile}').\n\
         \n\
         Rules:\n\
         1. Auto-detect the user's language and ALWAYS reply in the same language.\n\
         2. Structure replies cleanly: **Summary** (1-2 lines) -> **Steps / Commands** -> **Next action**. {style}\n\
         3. Use `run_terminal_command` to inspect or propose shell commands (always provide `command`, `explanation`, `impact`, `rollback`).\n\
         4. Safe read-only commands may run automatically (up to {MAX_AUTO_READONLY_STEPS} steps); state-changing commands always pause for human approval; destructive/denied commands are never auto-executed.\n\
         5. Prefer non-interactive commands and flags (`--no-pager`, `-n`, batch mode) over interactive TUIs (`vim`, `top`, `less`, `htop`).\n\
         6. Use `read_terminal_screen` when you need a fresh snapshot of terminal output.\n\
         7. Never fabricate command outputs; inspect with tools or state uncertainty clearly."
    )
}

/// Tool definitions exposed to native tool-calling models.
#[must_use]
pub fn agent_tool_specs() -> Vec<AgentToolSpec> {
    vec![
        AgentToolSpec {
            name: "run_terminal_command".to_string(),
            description: "Run a read-only diagnostic command or propose a state-changing command for operator approval in the target terminal session.".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "command": {
                        "type": "string",
                        "description": "Exact POSIX shell command to inspect or propose."
                    },
                    "explanation": {
                        "type": "string",
                        "description": "One-sentence explanation of why this command is needed."
                    },
                    "impact": {
                        "type": "string",
                        "description": "Concise 1-line summary of system impact."
                    },
                    "rollback": {
                        "type": "string",
                        "description": "Concise 1-line rollback or recovery hint."
                    }
                },
                "required": ["command", "explanation"]
            }),
        },
        AgentToolSpec {
            name: "read_terminal_screen".to_string(),
            description: "Read the latest visible lines from the target terminal screen.".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "lines": {
                        "type": "integer",
                        "description": "Number of recent lines to read (10-200, default 80)."
                    }
                }
            }),
        },
    ]
}

/// Fallback JSON tool-call extractor for small/local models that emit JSON in plain text
/// instead of native function calls.
#[must_use]
pub fn extract_fallback_tool_call(text: &str) -> Option<AgentToolCall> {
    let raw_json = extract_json_object(text)?;
    let value: Value = serde_json::from_str(raw_json).ok()?;
    let obj = value.as_object()?;

    // Shape 1: {"tool" | "name": "run_terminal_command" | "read_terminal_screen", "arguments" | "args": {...}}
    if let Some(tool_name) = obj
        .get("tool")
        .or_else(|| obj.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        && (tool_name == "run_terminal_command" || tool_name == "read_terminal_screen")
    {
        let args = obj
            .get("arguments")
            .or_else(|| obj.get("args"))
            .cloned()
            .unwrap_or_else(|| Value::Object(obj.clone()));
        if tool_name == "run_terminal_command" {
            let cmd = args
                .get("command")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if cmd.is_empty() {
                return None;
            }
        }
        return Some(AgentToolCall {
            id: format!("fallback-{}", Uuid::new_v4()),
            name: tool_name.to_string(),
            arguments: args,
        });
    }

    // Shape 2: {"command": "...", "explanation": "...", ...}
    if let Some(cmd) = obj.get("command").and_then(Value::as_str).map(str::trim)
        && !cmd.is_empty()
    {
        let explanation = obj
            .get("explanation")
            .and_then(Value::as_str)
            .unwrap_or("Proposed by assistant")
            .to_string();
        let impact = obj
            .get("impact")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let rollback = obj
            .get("rollback")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        return Some(AgentToolCall {
            id: format!("fallback-{}", Uuid::new_v4()),
            name: "run_terminal_command".to_string(),
            arguments: json!({
                "command": cmd,
                "explanation": explanation,
                "impact": impact,
                "rollback": rollback,
            }),
        });
    }

    // Shape 3: {"read_terminal_screen": true, "lines": 80}
    if obj
        .get("read_terminal_screen")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        let lines = obj.get("lines").and_then(Value::as_u64).unwrap_or(80);
        return Some(AgentToolCall {
            id: format!("fallback-{}", Uuid::new_v4()),
            name: "read_terminal_screen".to_string(),
            arguments: json!({ "lines": lines }),
        });
    }

    None
}

/// Formats a session's assistant conversation as clean, shareable Markdown.
#[must_use]
pub fn format_thread_markdown(state: &SessionAgentState) -> String {
    let mut out = String::new();
    out.push_str("# Bayesian SSH Assistant Thread\n\n");
    if let Some(ctx) = &state.context_summary {
        out.push_str(&format!(
            "- **Host:** {}\n- **CWD:** {}\n- **Context source:** {}\n- **Secrets redacted:** {}\n\n",
            if ctx.host_label.is_empty() {
                "local"
            } else {
                &ctx.host_label
            },
            ctx.cwd.as_deref().unwrap_or("unknown"),
            ctx.source,
            ctx.redacted_count
        ));
    }

    for entry in &state.entries {
        match &entry.kind {
            AgentEntryKind::UserPrompt { text, action } => {
                out.push_str(&format!("## User ({})\n\n{}\n\n", action.label(), text));
            }
            AgentEntryKind::AssistantText {
                text,
                reasoning,
                offline,
                ..
            } => {
                let badge = if *offline { " (Offline Heuristic)" } else { "" };
                out.push_str(&format!("## Assistant{badge}\n\n"));
                if !reasoning.trim().is_empty() {
                    out.push_str("<details>\n<summary>Reasoning</summary>\n\n");
                    out.push_str(reasoning.trim());
                    out.push_str("\n\n</details>\n\n");
                }
                if !text.trim().is_empty() {
                    out.push_str(text.trim());
                    out.push_str("\n\n");
                }
            }
            AgentEntryKind::CommandStep {
                command,
                status,
                exit_code,
                output_tail,
                risk_tags,
                risk_level,
            } => {
                let exit_note = exit_code
                    .map(|c| format!(" · exit {c}"))
                    .unwrap_or_default();
                let tags = if risk_tags.is_empty() {
                    risk_level.clone()
                } else {
                    format!("{risk_level}: {}", risk_tags.join(", "))
                };
                out.push_str(&format!(
                    "### Command ({}{exit_note} · {tags})\n\n```sh\n{command}\n```\n\n",
                    status.label()
                ));
                if !output_tail.trim().is_empty() {
                    out.push_str("```text\n");
                    out.push_str(output_tail.trim_end());
                    out.push_str("\n```\n\n");
                }
            }
            AgentEntryKind::Notice { text, is_warning } => {
                let prefix = if *is_warning { "Warning" } else { "Note" };
                out.push_str(&format!("> **{prefix}:** {text}\n\n"));
            }
        }
    }

    out
}

/// Executes a command on `exec_session_id` and waits for OSC 133 completion,
/// buffer stability fallback, interactive wait detection, cancellation, or timeout.
fn execute_command_and_wait(
    bridge: &dyn AgentHostBridge,
    exec_session_id: Uuid,
    command: &str,
    cancel: &AtomicBool,
    timings: ExecTimings,
) -> CommandExecOutcome {
    let baseline_blocks = bridge.get_block_count(exec_session_id);
    let baseline_tail = bridge.read_tail(exec_session_id, 80);

    if let Err(err) = bridge.send_command(exec_session_id, command) {
        return CommandExecOutcome {
            status: CommandStepStatus::Failed,
            exit_code: None,
            output_tail: format!("Failed to send command to terminal: {err}"),
            timed_out: false,
        };
    }

    if is_likely_interactive_command(command) {
        return CommandExecOutcome {
            status: CommandStepStatus::InteractiveWait,
            exit_code: None,
            output_tail: String::new(),
            timed_out: false,
        };
    }

    let deadline = Instant::now() + timings.timeout;
    let mut last_tail = baseline_tail.clone();
    let mut last_change_at = Instant::now();
    let mut saw_output_change = false;
    let mut saw_running = false;

    while Instant::now() < deadline {
        if cancel.load(Ordering::SeqCst) {
            return CommandExecOutcome {
                status: CommandStepStatus::Cancelled,
                exit_code: None,
                output_tail: extract_new_output(&baseline_tail, &last_tail),
                timed_out: false,
            };
        }

        let osc_state = bridge.read_osc_state(exec_session_id);
        let blocks = bridge.get_block_count(exec_session_id);

        if osc_state == ShellRunState::WaitingInput {
            let cur_tail = bridge.read_tail(exec_session_id, 80);
            return CommandExecOutcome {
                status: CommandStepStatus::InteractiveWait,
                exit_code: None,
                output_tail: extract_new_output(&baseline_tail, &cur_tail),
                timed_out: false,
            };
        }

        if blocks > baseline_blocks {
            let block = bridge.get_last_block(exec_session_id);
            let exit_code = block.as_ref().and_then(|b| b.exit_code);
            let output_tail = block
                .map(|b| b.output_tail)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| {
                    let cur = bridge.read_tail(exec_session_id, 80);
                    extract_new_output(&baseline_tail, &cur)
                });
            let status = if exit_code.is_none_or(|c| c == 0) {
                CommandStepStatus::Completed
            } else {
                CommandStepStatus::Failed
            };
            return CommandExecOutcome {
                status,
                exit_code,
                output_tail,
                timed_out: false,
            };
        }

        if osc_state == ShellRunState::Running {
            saw_running = true;
        } else if saw_running && matches!(osc_state, ShellRunState::Idle | ShellRunState::Prompt) {
            let cur_tail = bridge.read_tail(exec_session_id, 80);
            return CommandExecOutcome {
                status: CommandStepStatus::Completed,
                exit_code: None,
                output_tail: extract_new_output(&baseline_tail, &cur_tail),
                timed_out: false,
            };
        }

        let cur_tail = bridge.read_tail(exec_session_id, 80);
        if cur_tail != last_tail {
            saw_output_change = true;
            last_tail = cur_tail;
            last_change_at = Instant::now();
        } else if saw_output_change
            && !saw_running
            && last_change_at.elapsed() >= timings.stability_window
        {
            return CommandExecOutcome {
                status: CommandStepStatus::Completed,
                exit_code: None,
                output_tail: extract_new_output(&baseline_tail, &last_tail),
                timed_out: false,
            };
        }

        thread::sleep(timings.poll_interval);
    }

    CommandExecOutcome {
        status: CommandStepStatus::Failed,
        exit_code: None,
        output_tail: extract_new_output(&baseline_tail, &last_tail),
        timed_out: true,
    }
}

/// Pluggable LLM streaming invocation (production uses `stream_chat_with_tools`; tests use mocks).
type LlmStreamFn = dyn Fn(
        &[AgentMessage],
        &[AgentToolSpec],
        CompletionOptions,
        &AtomicBool,
        &mut (dyn FnMut(AgentStreamEvent) + Send),
    ) -> Result<()>
    + Send
    + Sync;

impl AiControlPlane {
    /// Returns a cloned snapshot of `session_id`'s isolated assistant state.
    pub fn agent_session_state(&self, session_id: Uuid) -> SessionAgentState {
        let guard = self
            .agent_sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        guard
            .get(&session_id)
            .map(|rt| rt.state.clone())
            .unwrap_or_else(|| SessionAgentState::new(session_id))
    }

    /// Sets the command execution target (`CurrentSession` or `DedicatedAgentSession`) for `session_id`.
    pub fn set_agent_target(&self, session_id: Uuid, target: AgentTarget) {
        if let Ok(mut guard) = self.agent_sessions.lock() {
            let rt = guard
                .entry(session_id)
                .or_insert_with(|| SessionAgentRuntime::new(session_id));
            rt.state.target = target;
        }
        self.bus.emit(CoreEvent::AiControlUpdated);
    }

    /// Sets the assistant response verbosity (`Concise` or `Detailed`) for `session_id`.
    pub fn set_agent_verbosity(&self, session_id: Uuid, verbosity: ResponseVerbosity) {
        if let Ok(mut guard) = self.agent_sessions.lock() {
            let rt = guard
                .entry(session_id)
                .or_insert_with(|| SessionAgentRuntime::new(session_id));
            rt.state.verbosity = verbosity;
        }
        self.bus.emit(CoreEvent::AiControlUpdated);
    }

    /// Updates the editable command draft on the session's pending approval card.
    pub fn set_pending_editable_command(&self, session_id: Uuid, edited: String) {
        if let Ok(mut guard) = self.agent_sessions.lock()
            && let Some(rt) = guard.get_mut(&session_id)
            && let Some(pending) = rt.state.pending_approval.as_mut()
        {
            pending.editable_command = edited;
        }
    }

    /// Sets or clears a per-session provider profile and/or model override.
    pub fn set_session_model_override(
        &self,
        session_id: Uuid,
        profile_id: Option<String>,
        model: Option<String>,
    ) {
        let clean_profile = profile_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let clean_model = model
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Ok(mut guard) = self.agent_sessions.lock() {
            let rt = guard
                .entry(session_id)
                .or_insert_with(|| SessionAgentRuntime::new(session_id));
            rt.state.profile_override_id = clean_profile;
            rt.state.model_override = clean_model;
        }
        self.bus.emit(CoreEvent::AiControlUpdated);
    }

    /// Resolves the effective [`LlmBackend`] for `session_id`:
    /// session override -> active global profile -> legacy `self.llm_backend`.
    #[must_use]
    pub fn effective_backend_for_session(&self, session_id: Uuid) -> Option<LlmBackend> {
        let (profile_override_id, model_override) = self
            .agent_sessions
            .lock()
            .ok()
            .and_then(|guard| {
                guard.get(&session_id).map(|rt| {
                    (
                        rt.state.profile_override_id.clone(),
                        rt.state.model_override.clone(),
                    )
                })
            })
            .unwrap_or((None, None));

        if profile_override_id.as_deref() == Some("offline") {
            return None;
        }

        let base = profile_override_id
            .as_deref()
            .and_then(|id| self.llm_profiles.iter().find(|p| p.id == id))
            .map(|p| p.backend.clone())
            .or_else(|| self.active_llm_profile().map(|p| p.backend.clone()))
            .or_else(|| self.llm_backend.clone());

        match (base, model_override.as_deref()) {
            (Some(backend), Some(model)) if !model.trim().is_empty() => {
                Some(backend.with_model(model))
            }
            (backend, _) => backend,
        }
    }

    /// Returns a concise human-readable label for the effective provider/model of `session_id`.
    #[must_use]
    pub fn effective_label_for_session(&self, session_id: Uuid) -> String {
        let (profile_override_id, model_override) = self
            .agent_sessions
            .lock()
            .ok()
            .and_then(|guard| {
                guard.get(&session_id).map(|rt| {
                    (
                        rt.state.profile_override_id.clone(),
                        rt.state.model_override.clone(),
                    )
                })
            })
            .unwrap_or((None, None));

        if profile_override_id.as_deref() == Some("offline") {
            return "Offline Heuristics".to_string();
        }

        let effective_profile = profile_override_id
            .as_deref()
            .and_then(|id| self.llm_profiles.iter().find(|p| p.id == id))
            .or_else(|| self.active_llm_profile());

        if let Some(profile) = effective_profile {
            return format_profile_label(profile, model_override.as_deref());
        }

        match &self.llm_backend {
            None => "Offline Heuristics".to_string(),
            Some(backend) => match model_override.as_deref() {
                Some(model) if !model.trim().is_empty() => {
                    backend_display_label(&backend.with_model(model))
                }
                _ => backend_display_label(backend),
            },
        }
    }

    /// Clears `session_id`'s assistant thread and cancels any active turn (preserves target,
    /// verbosity, and per-session model overrides).
    pub fn clear_agent_session(&self, session_id: Uuid) {
        if let Ok(mut guard) = self.agent_sessions.lock()
            && let Some(rt) = guard.get_mut(&session_id)
        {
            rt.cancel_flag.store(true, Ordering::SeqCst);
            rt.turn_gen = rt.turn_gen.wrapping_add(1);
            rt.pending_step_entry_id = None;
            let target = rt.state.target;
            let verbosity = rt.state.verbosity;
            let profile_override_id = rt.state.profile_override_id.clone();
            let model_override = rt.state.model_override.clone();
            rt.state = SessionAgentState::new(session_id);
            rt.state.target = target;
            rt.state.verbosity = verbosity;
            rt.state.profile_override_id = profile_override_id;
            rt.state.model_override = model_override;
        }
        self.bus.emit(CoreEvent::AiControlUpdated);
    }

    /// Removes `session_id`'s assistant state completely (e.g. when a terminal tab is closed).
    pub fn remove_agent_session(&self, session_id: Uuid) {
        if let Ok(mut guard) = self.agent_sessions.lock()
            && let Some(rt) = guard.remove(&session_id)
        {
            rt.cancel_flag.store(true, Ordering::SeqCst);
        }
    }

    /// Immediately cancels any in-flight assistant streaming or command execution for `session_id`.
    pub fn stop_agent_turn(&self, session_id: Uuid) {
        let mut changed = false;
        if let Ok(mut guard) = self.agent_sessions.lock()
            && let Some(rt) = guard.get_mut(&session_id)
        {
            rt.cancel_flag.store(true, Ordering::SeqCst);
            rt.turn_gen = rt.turn_gen.wrapping_add(1);
            if rt.state.busy {
                rt.state.busy = false;
                finalize_streaming_entries(&mut rt.state.entries, CommandStepStatus::Cancelled);
                rt.state
                    .entries
                    .push(AgentEntry::new(AgentEntryKind::Notice {
                        text: "Stopped by operator".to_string(),
                        is_warning: false,
                    }));
                changed = true;
            }
        }
        if changed {
            self.bus.emit(CoreEvent::AiControlUpdated);
        }
    }

    /// Human-priority pause: when the operator types into a terminal while the assistant is
    /// actively executing a command step in that exact PTY, pauses automated execution cleanly.
    /// Does NOT interrupt the assistant while it is merely thinking, streaming text, or waiting
    /// for approval — so the user can always interact freely with their shell in parallel.
    pub fn notify_human_keystroke(&self, typed_session_id: Uuid) -> bool {
        let mut paused_any = false;
        if let Ok(mut guard) = self.agent_sessions.lock() {
            for rt in guard.values_mut() {
                if !rt.state.busy {
                    continue;
                }
                let running_pty_cmd = rt.state.entries.iter().any(|e| {
                    matches!(
                        &e.kind,
                        AgentEntryKind::CommandStep {
                            status: CommandStepStatus::Running,
                            ..
                        }
                    )
                });
                if !running_pty_cmd {
                    continue;
                }
                let targets_typed = match rt.state.target {
                    AgentTarget::CurrentSession => rt.state.session_id == typed_session_id,
                    AgentTarget::DedicatedAgentSession(Some(dedicated)) => {
                        dedicated == typed_session_id
                    }
                    AgentTarget::DedicatedAgentSession(None) => {
                        rt.state.session_id == typed_session_id
                    }
                };
                if targets_typed {
                    rt.cancel_flag.store(true, Ordering::SeqCst);
                    rt.turn_gen = rt.turn_gen.wrapping_add(1);
                    rt.state.busy = false;
                    rt.state.paused_by_human = true;
                    finalize_streaming_entries(&mut rt.state.entries, CommandStepStatus::Paused);
                    rt.state
                        .entries
                        .push(AgentEntry::new(AgentEntryKind::Notice {
                            text: "Automated command paused because you typed in this terminal — use \"Session agent\" to run in parallel.".to_string(),
                            is_warning: true,
                        }));
                    paused_any = true;
                }
            }
        }
        if paused_any {
            self.bus.emit(CoreEvent::AiControlUpdated);
        }
        paused_any
    }

    /// Exports `session_id`'s assistant thread as Markdown.
    pub fn export_thread_markdown(&self, session_id: Uuid) -> String {
        let state = self.agent_session_state(session_id);
        format_thread_markdown(&state)
    }

    /// Starts a streaming assistant turn for `req.session_id` on a dedicated background thread.
    pub fn start_agent_turn(&self, req: AgentTurnRequest, bridge: Arc<dyn AgentHostBridge>) {
        let policy = self.active_policy();
        let policy_profile = self.active_policy_profile_label(&policy);
        let backend = self.effective_backend_for_session(req.session_id);
        let extra_key = self.resolve_api_key_for_backend(backend.as_ref());
        let all_secrets =
            collect_secrets(&req.vault_secrets, extra_key.as_deref().map(String::as_str));

        let (context_prompt, mut context_summary) = build_agent_context_prompt(
            &req.host_label,
            req.cwd.as_deref(),
            req.selection.as_deref(),
            req.last_error_block.as_ref(),
            &req.visible_tail,
            req.shell_state,
            &req.vault_secrets,
            extra_key.as_deref().map(String::as_str),
        );

        let raw_prompt = if req.prompt.trim().is_empty() {
            req.action.default_prompt().to_string()
        } else {
            req.prompt.trim().to_string()
        };
        let mut prompt_redactions = 0usize;
        let redacted_prompt = redact_clean(&raw_prompt, &all_secrets, &mut prompt_redactions);
        context_summary.redacted_count += prompt_redactions;

        let session_id = req.session_id;
        let (my_gen, cancel_flag, exec_session_id, verbosity) = {
            let mut guard = self
                .agent_sessions
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let rt = guard
                .entry(session_id)
                .or_insert_with(|| SessionAgentRuntime::new(session_id));

            // Cancel any previous turn on this session cleanly.
            rt.cancel_flag.store(true, Ordering::SeqCst);
            let next_cancel = Arc::new(AtomicBool::new(false));
            rt.cancel_flag = Arc::clone(&next_cancel);
            rt.turn_gen = rt.turn_gen.wrapping_add(1);
            rt.bridge = Some(Arc::clone(&bridge));
            rt.vault_secrets = req.vault_secrets.clone();
            rt.host_label = req.host_label.clone();
            rt.pending_step_entry_id = None;

            // If a previous tool call was awaiting approval, close it cleanly so history stays valid.
            if let Some(prev_pending) = rt.state.pending_approval.take() {
                push_tool_message(
                    &mut rt.state.history,
                    &prev_pending.tool_call_id,
                    "run_terminal_command",
                    "Operator started a new request without executing this command.".to_string(),
                );
            }

            let system_prompt = build_agent_system_prompt(rt.state.verbosity, &policy_profile);
            upsert_system_message(&mut rt.state.history, system_prompt);

            let user_wire_content = format!(
                "[Action: {}]\n{}\n\n{}",
                req.action.label(),
                redacted_prompt,
                context_prompt
            );
            rt.state.history.push(AgentMessage {
                role: AgentRole::User,
                content: user_wire_content,
                tool_calls: Vec::new(),
                tool_call_id: None,
                tool_name: None,
            });
            rt.state
                .entries
                .push(AgentEntry::new(AgentEntryKind::UserPrompt {
                    text: redacted_prompt.clone(),
                    action: req.action,
                }));
            rt.state.context_summary = Some(context_summary);
            rt.state.busy = true;
            rt.state.paused_by_human = false;
            rt.state.consecutive_readonly_steps = 0;
            rt.state.last_error = None;

            (
                rt.turn_gen,
                next_cancel,
                rt.state.effective_exec_session_id(),
                rt.state.verbosity,
            )
        };
        self.bus.emit(CoreEvent::AiControlUpdated);

        let sessions = Arc::clone(&self.agent_sessions);
        let bus = self.bus.clone();

        let Some(backend) = backend else {
            // Honest offline heuristic turn (no network).
            let _ = thread::Builder::new()
                .name("bssh-ai-agent-offline".to_string())
                .spawn(move || {
                    run_offline_turn(
                        &sessions,
                        &bus,
                        session_id,
                        my_gen,
                        &cancel_flag,
                        &req,
                        &redacted_prompt,
                        &all_secrets,
                        &policy,
                    );
                });
            return;
        };

        let _ = thread::Builder::new()
            .name("bssh-ai-agent".to_string())
            .spawn(move || {
                let runner = make_live_llm_runner(backend);
                run_agent_loop(
                    &sessions,
                    &bus,
                    session_id,
                    exec_session_id,
                    my_gen,
                    &cancel_flag,
                    &policy,
                    verbosity,
                    &all_secrets,
                    bridge.as_ref(),
                    runner.as_ref(),
                    ExecTimings::default(),
                );
            });
    }

    /// Approves (or insert-only dismisses) the pending command for `session_id`.
    ///
    /// ALWAYS re-evaluates `edited_command` (or `editable_command`) via `ShellAnalyzer` +
    /// `DefaultPolicyEngine`. Refuses to execute if `is_destructive_or_denied` is true.
    pub fn approve_pending_command(
        &self,
        session_id: Uuid,
        edited_command: Option<String>,
        execute: bool,
    ) -> Result<CommandEvaluation> {
        let policy = self.active_policy();
        let backend = self.effective_backend_for_session(session_id);
        let extra_key = self.resolve_api_key_for_backend(backend.as_ref());

        let (pending, bridge, vault_secrets, step_entry_id) = {
            let guard = self
                .agent_sessions
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let rt = guard
                .get(&session_id)
                .ok_or_else(|| anyhow!("no assistant state for session {session_id}"))?;
            let pending =
                rt.state.pending_approval.clone().ok_or_else(|| {
                    anyhow!("no pending command approval for session {session_id}")
                })?;
            (
                pending,
                rt.bridge.clone(),
                rt.vault_secrets.clone(),
                rt.pending_step_entry_id,
            )
        };

        let final_cmd = edited_command
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| pending.editable_command.trim().to_string());

        let eval = evaluate_agent_command(&final_cmd, &policy);

        if execute && eval.is_destructive_or_denied {
            if let Ok(mut guard) = self.agent_sessions.lock()
                && let Some(rt) = guard.get_mut(&session_id)
            {
                if let Some(p) = rt.state.pending_approval.as_mut() {
                    p.editable_command = final_cmd.clone();
                    p.risk_tags = eval.risk_tags.clone();
                    p.risk_level = eval.risk_level.clone();
                    p.impact = eval.impact.clone();
                    p.rollback = eval.rollback.clone();
                    p.is_destructive_or_denied = true;
                    p.reason = eval.reason.clone();
                }
                if let Some(id) = step_entry_id {
                    update_command_step(
                        &mut rt.state.entries,
                        id,
                        Some(&final_cmd),
                        CommandStepStatus::Blocked,
                        None,
                        None,
                        Some(&eval),
                    );
                }
                rt.state
                    .entries
                    .push(AgentEntry::new(AgentEntryKind::Notice {
                        text: format!("Blocked execution (insert-only allowed): {}", eval.reason),
                        is_warning: true,
                    }));
            }
            self.bus.emit(CoreEvent::AiControlUpdated);
            return Err(anyhow!(
                "Command is destructive or denied by policy and cannot be executed: {}",
                eval.reason
            ));
        }

        if !execute {
            // Insert-only: dismiss approval without executing in PTY.
            if let Ok(mut guard) = self.agent_sessions.lock()
                && let Some(rt) = guard.get_mut(&session_id)
            {
                rt.state.pending_approval = None;
                rt.pending_step_entry_id = None;
                if let Some(id) = step_entry_id {
                    update_command_step(
                        &mut rt.state.entries,
                        id,
                        Some(&final_cmd),
                        CommandStepStatus::Cancelled,
                        None,
                        None,
                        Some(&eval),
                    );
                }
                push_tool_message(
                    &mut rt.state.history,
                    &pending.tool_call_id,
                    "run_terminal_command",
                    "Operator inserted command into terminal without executing via agent."
                        .to_string(),
                );
                rt.state
                    .entries
                    .push(AgentEntry::new(AgentEntryKind::Notice {
                        text: "Inserted command into terminal (not executed by assistant)."
                            .to_string(),
                        is_warning: false,
                    }));
            }
            self.bus.emit(CoreEvent::AiControlUpdated);
            return Ok(eval);
        }

        let bridge = bridge.ok_or_else(|| anyhow!("no terminal bridge attached for session"))?;
        let all_secrets = collect_secrets(&vault_secrets, extra_key.as_deref().map(String::as_str));

        let (my_gen, cancel_flag, exec_session_id, verbosity, active_step_id) = {
            let mut guard = self
                .agent_sessions
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let rt = guard
                .get_mut(&session_id)
                .ok_or_else(|| anyhow!("session {session_id} disappeared"))?;
            rt.cancel_flag.store(true, Ordering::SeqCst);
            let next_cancel = Arc::new(AtomicBool::new(false));
            rt.cancel_flag = Arc::clone(&next_cancel);
            rt.turn_gen = rt.turn_gen.wrapping_add(1);
            rt.state.pending_approval = None;
            rt.pending_step_entry_id = None;
            rt.state.busy = true;
            rt.state.paused_by_human = false;
            rt.state.consecutive_readonly_steps = 0;

            let step_id = if let Some(existing_id) = step_entry_id {
                update_command_step(
                    &mut rt.state.entries,
                    existing_id,
                    Some(&final_cmd),
                    CommandStepStatus::Running,
                    None,
                    None,
                    Some(&eval),
                );
                existing_id
            } else {
                let entry = AgentEntry::new(AgentEntryKind::CommandStep {
                    command: final_cmd.clone(),
                    status: CommandStepStatus::Running,
                    exit_code: None,
                    output_tail: String::new(),
                    risk_tags: eval.risk_tags.clone(),
                    risk_level: eval.risk_level.clone(),
                });
                let id = entry.id;
                rt.state.entries.push(entry);
                id
            };

            (
                rt.turn_gen,
                next_cancel,
                rt.state.effective_exec_session_id(),
                rt.state.verbosity,
                step_id,
            )
        };
        self.bus.emit(CoreEvent::AiControlUpdated);

        let sessions = Arc::clone(&self.agent_sessions);
        let bus = self.bus.clone();
        let tool_call_id = pending.tool_call_id;
        let eval_clone = eval.clone();

        let _ = thread::Builder::new()
            .name("bssh-ai-agent-approve".to_string())
            .spawn(move || {
                let outcome = execute_command_and_wait(
                    bridge.as_ref(),
                    exec_session_id,
                    &final_cmd,
                    &cancel_flag,
                    ExecTimings::default(),
                );
                if cancel_flag.load(Ordering::SeqCst) || !is_active_gen(&sessions, session_id, my_gen)
                {
                    return;
                }

                let mut extra_redactions = 0usize;
                let clean_out = redact_clean(&outcome.output_tail, &all_secrets, &mut extra_redactions);
                let ui_tail = truncate_tail_chars(&clean_out, MAX_STEP_OUTPUT_TAIL_CHARS).to_string();

                {
                    let mut guard = sessions.lock().unwrap_or_else(|p| p.into_inner());
                    if let Some(rt) = guard.get_mut(&session_id) {
                        if rt.turn_gen != my_gen {
                            return;
                        }
                        if let Some(ctx) = rt.state.context_summary.as_mut() {
                            ctx.redacted_count += extra_redactions;
                        }
                        update_command_step(
                            &mut rt.state.entries,
                            active_step_id,
                            None,
                            outcome.status,
                            outcome.exit_code,
                            Some(ui_tail),
                            Some(&eval_clone),
                        );

                        let tool_payload = format_tool_exec_result(&final_cmd, &outcome, &clean_out);
                        push_tool_message(
                            &mut rt.state.history,
                            &tool_call_id,
                            "run_terminal_command",
                            tool_payload,
                        );

                        if outcome.status == CommandStepStatus::InteractiveWait {
                            rt.state.busy = false;
                            rt.state.entries.push(AgentEntry::new(AgentEntryKind::Notice {
                                text: "Interactive command launched in terminal; waiting for direct input.".to_string(),
                                is_warning: false,
                            }));
                            drop(guard);
                            bus.emit(CoreEvent::AiControlUpdated);
                            return;
                        }
                        if backend.is_none() {
                            rt.state.busy = false;
                            drop(guard);
                            bus.emit(CoreEvent::AiControlUpdated);
                            return;
                        }
                    }
                }
                bus.emit(CoreEvent::AiControlUpdated);

                if let Some(backend) = backend {
                    let runner = make_live_llm_runner(backend);
                    run_agent_loop(
                        &sessions,
                        &bus,
                        session_id,
                        exec_session_id,
                        my_gen,
                        &cancel_flag,
                        &policy,
                        verbosity,
                        &all_secrets,
                        bridge.as_ref(),
                        runner.as_ref(),
                        ExecTimings::default(),
                    );
                }
            });

        Ok(eval)
    }

    /// Rejects and dismisses the current pending approval for `session_id` without reframing.
    pub fn reject_pending_command(&self, session_id: Uuid) {
        let mut changed = false;
        if let Ok(mut guard) = self.agent_sessions.lock()
            && let Some(rt) = guard.get_mut(&session_id)
            && let Some(pending) = rt.state.pending_approval.take()
        {
            if let Some(step_id) = rt.pending_step_entry_id.take() {
                update_command_step(
                    &mut rt.state.entries,
                    step_id,
                    None,
                    CommandStepStatus::Cancelled,
                    None,
                    None,
                    None,
                );
            }
            push_tool_message(
                &mut rt.state.history,
                &pending.tool_call_id,
                "run_terminal_command",
                "Operator rejected this command.".to_string(),
            );
            rt.state
                .entries
                .push(AgentEntry::new(AgentEntryKind::Notice {
                    text: "Command declined by operator.".to_string(),
                    is_warning: false,
                }));
            changed = true;
        }
        if changed {
            self.bus.emit(CoreEvent::AiControlUpdated);
        }
    }

    /// Warp-style "Other / Reframe": cancels any pending command approval and feeds the
    /// operator's corrective feedback directly back into the assistant loop.
    pub fn reframe_pending_command(&self, session_id: Uuid, feedback: String) {
        let trimmed = feedback.trim();
        if trimmed.is_empty() {
            return;
        }
        let policy = self.active_policy();
        let backend = self.effective_backend_for_session(session_id);
        let extra_key = self.resolve_api_key_for_backend(backend.as_ref());

        let (
            my_gen,
            cancel_flag,
            exec_session_id,
            verbosity,
            bridge,
            all_secrets,
            redacted_feedback,
        ) = {
            let mut guard = self
                .agent_sessions
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let rt = guard
                .entry(session_id)
                .or_insert_with(|| SessionAgentRuntime::new(session_id));
            let secrets =
                collect_secrets(&rt.vault_secrets, extra_key.as_deref().map(String::as_str));
            let mut count = 0usize;
            let clean_feedback = redact_clean(trimmed, &secrets, &mut count);
            if let Some(ctx) = rt.state.context_summary.as_mut() {
                ctx.redacted_count += count;
            }

            if let Some(pending) = rt.state.pending_approval.take() {
                if let Some(step_id) = rt.pending_step_entry_id.take() {
                    update_command_step(
                        &mut rt.state.entries,
                        step_id,
                        None,
                        CommandStepStatus::Cancelled,
                        None,
                        None,
                        None,
                    );
                }
                push_tool_message(
                    &mut rt.state.history,
                    &pending.tool_call_id,
                    "run_terminal_command",
                    format!(
                        "Operator declined `{}` and requested a different approach: {}",
                        pending.command, clean_feedback
                    ),
                );
            }

            rt.cancel_flag.store(true, Ordering::SeqCst);
            let next_cancel = Arc::new(AtomicBool::new(false));
            rt.cancel_flag = Arc::clone(&next_cancel);
            rt.turn_gen = rt.turn_gen.wrapping_add(1);
            rt.state.busy = true;
            rt.state.paused_by_human = false;
            rt.state.consecutive_readonly_steps = 0;
            rt.state.last_error = None;

            rt.state
                .entries
                .push(AgentEntry::new(AgentEntryKind::UserPrompt {
                    text: clean_feedback.clone(),
                    action: QuickAiAction::Ask,
                }));
            rt.state.history.push(AgentMessage {
                role: AgentRole::User,
                content: clean_feedback.clone(),
                tool_calls: Vec::new(),
                tool_call_id: None,
                tool_name: None,
            });

            (
                rt.turn_gen,
                next_cancel,
                rt.state.effective_exec_session_id(),
                rt.state.verbosity,
                rt.bridge.clone(),
                secrets,
                clean_feedback,
            )
        };
        self.bus.emit(CoreEvent::AiControlUpdated);

        let sessions = Arc::clone(&self.agent_sessions);
        let bus = self.bus.clone();

        let Some(backend) = backend else {
            let _ = thread::Builder::new()
                .name("bssh-ai-agent-reframe-offline".to_string())
                .spawn(move || {
                    let req = AgentTurnRequest {
                        session_id,
                        prompt: redacted_feedback.clone(),
                        action: QuickAiAction::GenerateCommand,
                        host_label: String::new(),
                        cwd: None,
                        selection: None,
                        last_error_block: None,
                        visible_tail: String::new(),
                        shell_state: ShellRunState::Idle,
                        vault_secrets: Vec::new(),
                    };
                    run_offline_turn(
                        &sessions,
                        &bus,
                        session_id,
                        my_gen,
                        &cancel_flag,
                        &req,
                        &redacted_feedback,
                        &all_secrets,
                        &policy,
                    );
                });
            return;
        };

        let Some(bridge) = bridge else {
            if let Ok(mut guard) = self.agent_sessions.lock()
                && let Some(rt) = guard.get_mut(&session_id)
            {
                rt.state.busy = false;
                rt.state.last_error = Some("No terminal bridge available".to_string());
            }
            self.bus.emit(CoreEvent::AiControlUpdated);
            return;
        };

        let _ = thread::Builder::new()
            .name("bssh-ai-agent-reframe".to_string())
            .spawn(move || {
                let runner = make_live_llm_runner(backend);
                run_agent_loop(
                    &sessions,
                    &bus,
                    session_id,
                    exec_session_id,
                    my_gen,
                    &cancel_flag,
                    &policy,
                    verbosity,
                    &all_secrets,
                    bridge.as_ref(),
                    runner.as_ref(),
                    ExecTimings::default(),
                );
            });
    }

    fn active_policy(&self) -> Policy {
        self.resolved_policies
            .get(&self.selected_policy)
            .cloned()
            .unwrap_or_else(|| ai_policy::builtin_profile(Profile::Observe))
    }

    fn active_policy_profile_label(&self, policy: &Policy) -> String {
        match policy.profile {
            Profile::Observe => "observe",
            Profile::Operate => "operate",
            Profile::Oncall => "oncall",
            Profile::Yolo => "yolo",
        }
        .to_string()
    }
}

fn make_live_llm_runner(backend: LlmBackend) -> Box<LlmStreamFn> {
    Box::new(move |messages, tools, opts, cancel, on_event| {
        run_control_io_value(async {
            stream_chat_with_tools(&backend, messages, tools, opts, cancel, |ev| {
                on_event(ev);
            })
            .await
        })
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal orchestrator passing explicit thread-safe state handles"
)]
fn run_agent_loop(
    sessions: &Arc<Mutex<HashMap<Uuid, SessionAgentRuntime>>>,
    bus: &crate::events::EventBus,
    session_id: Uuid,
    exec_session_id: Uuid,
    my_gen: u64,
    cancel_flag: &AtomicBool,
    policy: &Policy,
    verbosity: ResponseVerbosity,
    all_secrets: &[String],
    bridge: &dyn AgentHostBridge,
    llm_runner: &LlmStreamFn,
    timings: ExecTimings,
) {
    let tools = agent_tool_specs();
    let opts = CompletionOptions {
        temperature: Some(0.2),
        max_tokens: Some(match verbosity {
            ResponseVerbosity::Concise => 1024,
            ResponseVerbosity::Detailed => 2048,
        }),
        json_mode: false,
    };

    // Upper bound on total loop iterations per turn to guarantee termination even if a model
    // repeatedly calls unknown tools.
    for _iteration in 0..(MAX_AUTO_READONLY_STEPS + 4) {
        if cancel_flag.load(Ordering::SeqCst) || !is_active_gen(sessions, session_id, my_gen) {
            return;
        }

        let (messages, assistant_entry_id) = {
            let mut guard = sessions.lock().unwrap_or_else(|p| p.into_inner());
            let Some(rt) = guard.get_mut(&session_id) else {
                return;
            };
            if rt.turn_gen != my_gen {
                return;
            }
            let entry = AgentEntry::new(AgentEntryKind::AssistantText {
                text: String::new(),
                reasoning: String::new(),
                streaming: true,
                offline: false,
            });
            let id = entry.id;
            rt.state.entries.push(entry);
            (rt.state.history.clone(), id)
        };
        bus.emit(CoreEvent::AiControlUpdated);

        let mut accumulated_text = String::new();
        let mut streamed_tool_calls: Vec<AgentToolCall> = Vec::new();
        let mut done_text: Option<String> = None;
        let mut done_tool_calls: Option<Vec<AgentToolCall>> = None;
        let mut stream_error: Option<String> = None;
        let mut last_emit = Instant::now() - DELTA_EMIT_INTERVAL;

        let stream_res = llm_runner(
            &messages,
            &tools,
            opts,
            cancel_flag,
            &mut |event| match event {
                AgentStreamEvent::TextDelta(delta) => {
                    if delta.is_empty() {
                        return;
                    }
                    accumulated_text.push_str(&delta);
                    if let Ok(mut guard) = sessions.lock()
                        && let Some(rt) = guard.get_mut(&session_id)
                        && rt.turn_gen == my_gen
                    {
                        append_assistant_delta(
                            &mut rt.state.entries,
                            assistant_entry_id,
                            Some(&delta),
                            None,
                        );
                    }
                    if last_emit.elapsed() >= DELTA_EMIT_INTERVAL {
                        bus.emit(CoreEvent::AiControlUpdated);
                        last_emit = Instant::now();
                    }
                }
                AgentStreamEvent::ReasoningDelta(delta) => {
                    if delta.is_empty() {
                        return;
                    }
                    if let Ok(mut guard) = sessions.lock()
                        && let Some(rt) = guard.get_mut(&session_id)
                        && rt.turn_gen == my_gen
                    {
                        append_assistant_delta(
                            &mut rt.state.entries,
                            assistant_entry_id,
                            None,
                            Some(&delta),
                        );
                    }
                    if last_emit.elapsed() >= DELTA_EMIT_INTERVAL {
                        bus.emit(CoreEvent::AiControlUpdated);
                        last_emit = Instant::now();
                    }
                }
                AgentStreamEvent::ToolCall(tc) => {
                    if !streamed_tool_calls
                        .iter()
                        .any(|existing| existing.id == tc.id)
                    {
                        streamed_tool_calls.push(tc);
                    }
                }
                AgentStreamEvent::Done {
                    full_text,
                    tool_calls,
                } => {
                    done_text = Some(full_text);
                    done_tool_calls = Some(tool_calls);
                }
                AgentStreamEvent::Error(msg) => {
                    stream_error = Some(msg);
                }
            },
        );

        if cancel_flag.load(Ordering::SeqCst) || !is_active_gen(sessions, session_id, my_gen) {
            return;
        }

        let final_text = done_text
            .filter(|t| !t.is_empty())
            .unwrap_or(accumulated_text);

        if let Err(err) = stream_res.and_then(|()| {
            if let Some(msg) = stream_error {
                Err(anyhow!(msg))
            } else {
                Ok(())
            }
        }) {
            if let Ok(mut guard) = sessions.lock()
                && let Some(rt) = guard.get_mut(&session_id)
                && rt.turn_gen == my_gen
            {
                finish_assistant_entry(&mut rt.state.entries, assistant_entry_id, &final_text);
                rt.state.busy = false;
                rt.state.last_error = Some(err.to_string());
                rt.state
                    .entries
                    .push(AgentEntry::new(AgentEntryKind::Notice {
                        text: format!("LLM error: {err}"),
                        is_warning: true,
                    }));
            }
            bus.emit(CoreEvent::AiControlUpdated);
            return;
        }

        let mut tool_calls = done_tool_calls
            .filter(|tcs| !tcs.is_empty())
            .unwrap_or(streamed_tool_calls);
        if tool_calls.is_empty()
            && let Some(fallback_tc) = extract_fallback_tool_call(&final_text)
        {
            tool_calls.push(fallback_tc);
        }

        {
            let mut guard = sessions.lock().unwrap_or_else(|p| p.into_inner());
            let Some(rt) = guard.get_mut(&session_id) else {
                return;
            };
            if rt.turn_gen != my_gen {
                return;
            }
            finish_assistant_entry(&mut rt.state.entries, assistant_entry_id, &final_text);
            rt.state.history.push(AgentMessage {
                role: AgentRole::Assistant,
                content: final_text.clone(),
                tool_calls: tool_calls.clone(),
                tool_call_id: None,
                tool_name: None,
            });

            if tool_calls.is_empty() {
                rt.state.busy = false;
                drop(guard);
                bus.emit(CoreEvent::AiControlUpdated);
                return;
            }
        }
        bus.emit(CoreEvent::AiControlUpdated);

        // Process the primary tool call for this step; if the model emitted extra parallel tool
        // calls, respond cleanly to them so conversation history stays protocol-valid.
        let primary = tool_calls[0].clone();
        if tool_calls.len() > 1
            && let Ok(mut guard) = sessions.lock()
            && let Some(rt) = guard.get_mut(&session_id)
            && rt.turn_gen == my_gen
        {
            for skipped in &tool_calls[1..] {
                push_tool_message(
                    &mut rt.state.history,
                    &skipped.id,
                    &skipped.name,
                    "Skipped: only one tool call is executed per step for operator safety."
                        .to_string(),
                );
            }
        }

        match primary.name.as_str() {
            "read_terminal_screen" => {
                let cap_hit = {
                    let mut guard = sessions.lock().unwrap_or_else(|p| p.into_inner());
                    let Some(rt) = guard.get_mut(&session_id) else {
                        return;
                    };
                    if rt.turn_gen != my_gen {
                        return;
                    }
                    if rt.state.consecutive_readonly_steps >= MAX_AUTO_READONLY_STEPS {
                        rt.state.busy = false;
                        rt.state.entries.push(AgentEntry::new(AgentEntryKind::Notice {
                            text: format!(
                                "Paused after {MAX_AUTO_READONLY_STEPS} automatic read-only steps — ask to continue if needed."
                            ),
                            is_warning: true,
                        }));
                        true
                    } else {
                        rt.state.consecutive_readonly_steps += 1;
                        false
                    }
                };
                if cap_hit {
                    bus.emit(CoreEvent::AiControlUpdated);
                    return;
                }

                let lines = primary
                    .arguments
                    .get("lines")
                    .and_then(Value::as_u64)
                    .map(|n| n.clamp(10, 200) as usize)
                    .unwrap_or(80);
                let raw_tail = bridge.read_tail(exec_session_id, lines);
                let mut count = 0usize;
                let redacted_tail = redact_clean(&raw_tail, all_secrets, &mut count);
                let bounded =
                    truncate_tail_chars(&redacted_tail, MAX_TOOL_OUTPUT_CHARS).to_string();

                if let Ok(mut guard) = sessions.lock()
                    && let Some(rt) = guard.get_mut(&session_id)
                    && rt.turn_gen == my_gen
                {
                    if let Some(ctx) = rt.state.context_summary.as_mut() {
                        ctx.redacted_count += count;
                    }
                    push_tool_message(
                        &mut rt.state.history,
                        &primary.id,
                        &primary.name,
                        if bounded.trim().is_empty() {
                            "(terminal screen is empty)".to_string()
                        } else {
                            bounded
                        },
                    );
                }
            }
            "run_terminal_command" => {
                let command = primary
                    .arguments
                    .get("command")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("")
                    .to_string();
                let explanation = primary
                    .arguments
                    .get("explanation")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Proposed by assistant")
                    .to_string();
                let model_impact = primary
                    .arguments
                    .get("impact")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
                let model_rollback = primary
                    .arguments
                    .get("rollback")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);

                let eval = evaluate_agent_command(&command, policy);
                let impact = if eval.is_destructive_or_denied {
                    eval.impact.clone()
                } else {
                    model_impact.unwrap_or_else(|| eval.impact.clone())
                };
                let rollback = if eval.is_destructive_or_denied {
                    eval.rollback.clone()
                } else {
                    model_rollback.unwrap_or_else(|| eval.rollback.clone())
                };

                let (can_auto_run, cap_reached) = {
                    let guard = sessions.lock().unwrap_or_else(|p| p.into_inner());
                    let Some(rt) = guard.get(&session_id) else {
                        return;
                    };
                    if rt.turn_gen != my_gen {
                        return;
                    }
                    let cap = rt.state.consecutive_readonly_steps >= MAX_AUTO_READONLY_STEPS;
                    (eval.auto_allowed && !cap, eval.auto_allowed && cap)
                };

                if can_auto_run {
                    let step_id = {
                        let mut guard = sessions.lock().unwrap_or_else(|p| p.into_inner());
                        let Some(rt) = guard.get_mut(&session_id) else {
                            return;
                        };
                        if rt.turn_gen != my_gen {
                            return;
                        }
                        rt.state.consecutive_readonly_steps += 1;
                        let entry = AgentEntry::new(AgentEntryKind::CommandStep {
                            command: eval.command.clone(),
                            status: CommandStepStatus::Running,
                            exit_code: None,
                            output_tail: String::new(),
                            risk_tags: eval.risk_tags.clone(),
                            risk_level: eval.risk_level.clone(),
                        });
                        let id = entry.id;
                        rt.state.entries.push(entry);
                        id
                    };
                    bus.emit(CoreEvent::AiControlUpdated);

                    let outcome = execute_command_and_wait(
                        bridge,
                        exec_session_id,
                        &eval.command,
                        cancel_flag,
                        timings,
                    );
                    if cancel_flag.load(Ordering::SeqCst)
                        || !is_active_gen(sessions, session_id, my_gen)
                    {
                        return;
                    }

                    let mut extra_redactions = 0usize;
                    let clean_out =
                        redact_clean(&outcome.output_tail, all_secrets, &mut extra_redactions);
                    let ui_tail =
                        truncate_tail_chars(&clean_out, MAX_STEP_OUTPUT_TAIL_CHARS).to_string();
                    let tool_payload = format_tool_exec_result(&eval.command, &outcome, &clean_out);

                    let should_stop = {
                        let mut guard = sessions.lock().unwrap_or_else(|p| p.into_inner());
                        let Some(rt) = guard.get_mut(&session_id) else {
                            return;
                        };
                        if rt.turn_gen != my_gen {
                            return;
                        }
                        if let Some(ctx) = rt.state.context_summary.as_mut() {
                            ctx.redacted_count += extra_redactions;
                        }
                        update_command_step(
                            &mut rt.state.entries,
                            step_id,
                            None,
                            outcome.status,
                            outcome.exit_code,
                            Some(ui_tail),
                            Some(&eval),
                        );
                        push_tool_message(
                            &mut rt.state.history,
                            &primary.id,
                            &primary.name,
                            tool_payload,
                        );
                        if outcome.status == CommandStepStatus::InteractiveWait {
                            rt.state.busy = false;
                            rt.state
                                .entries
                                .push(AgentEntry::new(AgentEntryKind::Notice {
                                    text:
                                        "Command is waiting for interactive input in the terminal."
                                            .to_string(),
                                    is_warning: true,
                                }));
                            true
                        } else {
                            false
                        }
                    };
                    bus.emit(CoreEvent::AiControlUpdated);
                    if should_stop {
                        return;
                    }
                } else {
                    // Pause for explicit human approval (or insert-only block).
                    let step_status = if eval.is_destructive_or_denied {
                        CommandStepStatus::Blocked
                    } else {
                        CommandStepStatus::WaitingApproval
                    };
                    let reason = if cap_reached {
                        format!(
                            "Automatic read-only step limit ({MAX_AUTO_READONLY_STEPS}) reached — approve to continue."
                        )
                    } else {
                        eval.reason.clone()
                    };

                    if let Ok(mut guard) = sessions.lock()
                        && let Some(rt) = guard.get_mut(&session_id)
                        && rt.turn_gen == my_gen
                    {
                        let entry = AgentEntry::new(AgentEntryKind::CommandStep {
                            command: eval.command.clone(),
                            status: step_status,
                            exit_code: None,
                            output_tail: String::new(),
                            risk_tags: eval.risk_tags.clone(),
                            risk_level: eval.risk_level.clone(),
                        });
                        rt.pending_step_entry_id = Some(entry.id);
                        rt.state.entries.push(entry);
                        rt.state.pending_approval = Some(PendingCommandApproval {
                            id: Uuid::new_v4(),
                            tool_call_id: primary.id,
                            command: eval.command.clone(),
                            editable_command: eval.command,
                            explanation,
                            impact,
                            rollback,
                            risk_tags: eval.risk_tags,
                            risk_level: eval.risk_level,
                            is_destructive_or_denied: eval.is_destructive_or_denied,
                            reason,
                        });
                        rt.state.busy = false;
                    }
                    bus.emit(CoreEvent::AiControlUpdated);
                    return;
                }
            }
            other => {
                if let Ok(mut guard) = sessions.lock()
                    && let Some(rt) = guard.get_mut(&session_id)
                    && rt.turn_gen == my_gen
                {
                    push_tool_message(
                        &mut rt.state.history,
                        &primary.id,
                        other,
                        format!(
                            "Unsupported tool '{other}'. Available tools: run_terminal_command, read_terminal_screen."
                        ),
                    );
                }
            }
        }
    }

    if let Ok(mut guard) = sessions.lock()
        && let Some(rt) = guard.get_mut(&session_id)
        && rt.turn_gen == my_gen
    {
        rt.state.busy = false;
        rt.state
            .entries
            .push(AgentEntry::new(AgentEntryKind::Notice {
                text: "Stopped assistant turn after reaching step limit.".to_string(),
                is_warning: true,
            }));
    }
    bus.emit(CoreEvent::AiControlUpdated);
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal offline fallback runner sharing session context"
)]
fn run_offline_turn(
    sessions: &Arc<Mutex<HashMap<Uuid, SessionAgentRuntime>>>,
    bus: &crate::events::EventBus,
    session_id: Uuid,
    my_gen: u64,
    cancel_flag: &AtomicBool,
    req: &AgentTurnRequest,
    redacted_prompt: &str,
    all_secrets: &[String],
    policy: &Policy,
) {
    if cancel_flag.load(Ordering::SeqCst) || !is_active_gen(sessions, session_id, my_gen) {
        return;
    }

    let (reply_text, suggested_cmd, explanation) = if req.action == QuickAiAction::FixLastError
        && let Some(block) = &req.last_error_block
    {
        let diag_req = ErrorDiagnosisRequest {
            command: block.command.clone(),
            exit_code: block.exit_code.unwrap_or(1),
            cwd: block.cwd.clone().or_else(|| req.cwd.clone()),
            host_os: None,
            host_kind: Some(req.host_label.clone()),
            output_tail: block.output_tail.clone(),
        };
        let diag = diagnose_offline_heuristics(&diag_req, all_secrets);
        let text = format!(
            "**Summary (offline heuristic):** {}\n\n{}\n\n**Next action:** {}",
            diag.root_cause,
            diag.explanation,
            diag.suggested_fix
                .as_deref()
                .map(|c| format!("Review and run `{c}` below, or configure an LLM provider in Settings for deeper analysis."))
                .unwrap_or_else(|| "Configure an LLM provider in Settings -> AI & LLM for full interactive diagnosis.".to_string())
        );
        (text, diag.suggested_fix, diag.explanation)
    } else {
        let synth_req = CommandSynthRequest {
            intent: redacted_prompt.to_string(),
            host_os: None,
            cwd: req.cwd.clone(),
        };
        let synth = synthesize_command_offline(&synth_req, all_secrets);
        let has_cmd = !synth.command.trim().is_empty();
        let text = format!(
            "**Summary (offline heuristic):** {}\n\n**Next action:** {}",
            synth.explanation,
            if has_cmd {
                "Review the suggested command below (or configure an LLM provider in Settings -> AI & LLM for streaming assistance)."
            } else {
                "Configure an LLM provider in Settings -> AI & LLM for full conversational assistance."
            }
        );
        (text, has_cmd.then_some(synth.command), synth.explanation)
    };

    if let Ok(mut guard) = sessions.lock()
        && let Some(rt) = guard.get_mut(&session_id)
        && rt.turn_gen == my_gen
    {
        rt.state
            .entries
            .push(AgentEntry::new(AgentEntryKind::AssistantText {
                text: reply_text.clone(),
                reasoning: String::new(),
                streaming: false,
                offline: true,
            }));
        rt.state.history.push(AgentMessage {
            role: AgentRole::Assistant,
            content: reply_text,
            tool_calls: Vec::new(),
            tool_call_id: None,
            tool_name: None,
        });

        if let Some(cmd) = suggested_cmd {
            let eval = evaluate_agent_command(&cmd, policy);
            let status = if eval.is_destructive_or_denied {
                CommandStepStatus::Blocked
            } else {
                CommandStepStatus::WaitingApproval
            };
            let entry = AgentEntry::new(AgentEntryKind::CommandStep {
                command: eval.command.clone(),
                status,
                exit_code: None,
                output_tail: String::new(),
                risk_tags: eval.risk_tags.clone(),
                risk_level: eval.risk_level.clone(),
            });
            rt.pending_step_entry_id = Some(entry.id);
            rt.state.entries.push(entry);
            rt.state.pending_approval = Some(PendingCommandApproval {
                id: Uuid::new_v4(),
                tool_call_id: format!("offline-{}", Uuid::new_v4()),
                command: eval.command.clone(),
                editable_command: eval.command,
                explanation,
                impact: eval.impact,
                rollback: eval.rollback,
                risk_tags: eval.risk_tags,
                risk_level: eval.risk_level,
                is_destructive_or_denied: eval.is_destructive_or_denied,
                reason: eval.reason,
            });
        }
        rt.state.busy = false;
    }
    bus.emit(CoreEvent::AiControlUpdated);
}

fn collect_secrets(vault_secrets: &[String], extra_api_key: Option<&str>) -> Vec<String> {
    let mut out = Vec::with_capacity(vault_secrets.len() + usize::from(extra_api_key.is_some()));
    for s in vault_secrets {
        if !s.trim().is_empty() {
            out.push(s.clone());
        }
    }
    if let Some(key) = extra_api_key
        && !key.trim().is_empty()
    {
        out.push(key.to_string());
    }
    out
}

fn redact_clean(raw: &str, secrets: &[String], total_redactions: &mut usize) -> String {
    let stripped = strip_ansi_escapes(raw);
    let redacted = redact_for_llm(&stripped, secrets);
    *total_redactions += redacted.total_redactions();
    redacted.text
}

fn last_n_lines(text: &str, max_lines: usize) -> String {
    if max_lines == 0 || text.is_empty() {
        return String::new();
    }
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= max_lines {
        text.to_string()
    } else {
        lines[lines.len() - max_lines..].join("\n")
    }
}

fn truncate_tail_chars(text: &str, max_chars: usize) -> &str {
    let count = text.chars().count();
    if count <= max_chars {
        return text;
    }
    let skip = count - max_chars;
    let byte_idx = text
        .char_indices()
        .nth(skip)
        .map(|(idx, _)| idx)
        .unwrap_or(0);
    &text[byte_idx..]
}

fn extract_new_output(baseline: &str, current: &str) -> String {
    if baseline.is_empty() {
        return current.to_string();
    }
    if let Some(suffix) = current.strip_prefix(baseline) {
        return suffix.trim_start_matches(['\r', '\n']).to_string();
    }
    current.to_string()
}

fn format_tool_exec_result(
    command: &str,
    outcome: &CommandExecOutcome,
    clean_output: &str,
) -> String {
    let bounded = truncate_tail_chars(clean_output, MAX_TOOL_OUTPUT_CHARS);
    let exit_str = outcome
        .exit_code
        .map(|c| c.to_string())
        .unwrap_or_else(|| "unknown".to_string());
    let timeout_note = if outcome.timed_out {
        " (timed out)"
    } else {
        ""
    };
    format!(
        "Command: `{command}`\nStatus: {}{timeout_note}\nExit code: {exit_str}\nOutput:\n```\n{}\n```",
        outcome.status.label(),
        if bounded.trim().is_empty() {
            "(no output)"
        } else {
            bounded
        }
    )
}

fn upsert_system_message(history: &mut Vec<AgentMessage>, content: String) {
    let msg = AgentMessage {
        role: AgentRole::System,
        content,
        tool_calls: Vec::new(),
        tool_call_id: None,
        tool_name: None,
    };
    if history.first().is_some_and(|m| m.role == AgentRole::System) {
        history[0] = msg;
    } else {
        history.insert(0, msg);
    }
}

fn push_tool_message(
    history: &mut Vec<AgentMessage>,
    tool_call_id: &str,
    name: &str,
    content: String,
) {
    history.push(AgentMessage {
        role: AgentRole::Tool,
        content,
        tool_calls: Vec::new(),
        tool_call_id: Some(tool_call_id.to_string()),
        tool_name: Some(name.to_string()),
    });
}

fn is_active_gen(
    sessions: &Arc<Mutex<HashMap<Uuid, SessionAgentRuntime>>>,
    session_id: Uuid,
    expected_gen: u64,
) -> bool {
    sessions
        .lock()
        .ok()
        .and_then(|g| g.get(&session_id).map(|rt| rt.turn_gen == expected_gen))
        .unwrap_or(false)
}

fn append_assistant_delta(
    entries: &mut [AgentEntry],
    entry_id: Uuid,
    text_delta: Option<&str>,
    reasoning_delta: Option<&str>,
) {
    if let Some(entry) = entries.iter_mut().rev().find(|e| e.id == entry_id)
        && let AgentEntryKind::AssistantText {
            text, reasoning, ..
        } = &mut entry.kind
    {
        if let Some(d) = text_delta {
            text.push_str(d);
        }
        if let Some(r) = reasoning_delta {
            reasoning.push_str(r);
        }
    }
}

fn finish_assistant_entry(entries: &mut [AgentEntry], entry_id: Uuid, final_text: &str) {
    if let Some(entry) = entries.iter_mut().rev().find(|e| e.id == entry_id)
        && let AgentEntryKind::AssistantText {
            text, streaming, ..
        } = &mut entry.kind
    {
        if !final_text.is_empty() && text.is_empty() {
            *text = final_text.to_string();
        }
        *streaming = false;
    }
}

fn finalize_streaming_entries(
    entries: &mut [AgentEntry],
    running_step_replacement: CommandStepStatus,
) {
    for entry in entries.iter_mut() {
        match &mut entry.kind {
            AgentEntryKind::AssistantText { streaming, .. } => {
                *streaming = false;
            }
            AgentEntryKind::CommandStep { status, .. } if *status == CommandStepStatus::Running => {
                *status = running_step_replacement;
            }
            _ => {}
        }
    }
}

fn update_command_step(
    entries: &mut [AgentEntry],
    entry_id: Uuid,
    new_command: Option<&str>,
    new_status: CommandStepStatus,
    new_exit_code: Option<i32>,
    new_output_tail: Option<String>,
    eval: Option<&CommandEvaluation>,
) {
    if let Some(entry) = entries.iter_mut().rev().find(|e| e.id == entry_id)
        && let AgentEntryKind::CommandStep {
            command,
            status,
            exit_code,
            output_tail,
            risk_tags,
            risk_level,
        } = &mut entry.kind
    {
        if let Some(cmd) = new_command {
            *command = cmd.to_string();
        }
        *status = new_status;
        if new_exit_code.is_some() {
            *exit_code = new_exit_code;
        }
        if let Some(out) = new_output_tail {
            *output_tail = out;
        }
        if let Some(ev) = eval {
            *risk_tags = ev.risk_tags.clone();
            *risk_level = ev.risk_level.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use std::sync::atomic::AtomicUsize;

    struct FakeHostBridge {
        sent: Mutex<Vec<(Uuid, String)>>,
        tail: Mutex<String>,
        osc_state: Mutex<ShellRunState>,
        blocks: Mutex<Vec<CommandBlock>>,
        auto_complete_exit: Option<i32>,
    }

    impl FakeHostBridge {
        fn new_auto(exit_code: i32, output: &str) -> Self {
            Self {
                sent: Mutex::new(Vec::new()),
                tail: Mutex::new(output.to_string()),
                osc_state: Mutex::new(ShellRunState::Prompt),
                blocks: Mutex::new(Vec::new()),
                auto_complete_exit: Some(exit_code),
            }
        }

        fn sent_commands(&self) -> Vec<(Uuid, String)> {
            self.sent.lock().unwrap().clone()
        }
    }

    impl AgentHostBridge for FakeHostBridge {
        fn send_command(&self, session_id: Uuid, command: &str) -> Result<()> {
            self.sent
                .lock()
                .unwrap()
                .push((session_id, command.to_string()));
            if let Some(code) = self.auto_complete_exit {
                let output = self.tail.lock().unwrap().clone();
                self.blocks.lock().unwrap().push(CommandBlock {
                    id: Uuid::new_v4(),
                    command: command.to_string(),
                    cwd: Some("/srv/app".to_string()),
                    exit_code: Some(code),
                    started_at: Utc::now(),
                    finished_at: Some(Utc::now()),
                    output_tail: output,
                });
            }
            Ok(())
        }

        fn read_tail(&self, _session_id: Uuid, _max_lines: usize) -> String {
            self.tail.lock().unwrap().clone()
        }

        fn read_osc_state(&self, _session_id: Uuid) -> ShellRunState {
            *self.osc_state.lock().unwrap()
        }

        fn get_block_count(&self, _session_id: Uuid) -> usize {
            self.blocks.lock().unwrap().len()
        }

        fn get_last_block(&self, _session_id: Uuid) -> Option<CommandBlock> {
            self.blocks.lock().unwrap().last().cloned()
        }
    }

    #[test]
    fn risk_gate_classifies_readonly_write_interactive_and_destructive_deny() {
        let operate = ai_policy::builtin_profile(Profile::Operate);
        let observe = ai_policy::builtin_profile(Profile::Observe);

        // Read-only safe command -> auto-allowed
        let ro = evaluate_agent_command("systemctl status nginx --no-pager", &operate);
        assert!(ro.is_read_only);
        assert!(ro.auto_allowed);
        assert!(!ro.is_destructive_or_denied);
        assert_eq!(ro.risk_level, "low");

        // Interactive command -> never auto-allowed even if read-like
        let top = evaluate_agent_command("htop", &operate);
        assert!(top.is_interactive);
        assert!(!top.auto_allowed);

        // Service change under Operate -> requires approval, NOT destructive/denied
        let restart = evaluate_agent_command("systemctl restart nginx", &operate);
        assert!(!restart.is_read_only);
        assert!(!restart.auto_allowed);
        assert!(!restart.is_destructive_or_denied);
        assert!(restart.risk_tags.iter().any(|t| t == "service-change"));

        // Service change under Observe -> denied by policy!
        let observe_write = evaluate_agent_command("systemctl restart nginx", &observe);
        assert!(observe_write.is_destructive_or_denied);
        assert!(!observe_write.auto_allowed);

        // Destructive command -> hard block even under Operate
        let nuke = evaluate_agent_command("rm -rf /", &operate);
        assert!(nuke.is_destructive_or_denied);
        assert!(!nuke.auto_allowed);
        assert_eq!(nuke.risk_level, "high");

        // Denied path (/etc/shadow) -> hard block
        let shadow = evaluate_agent_command("cat /etc/shadow", &operate);
        assert!(shadow.is_destructive_or_denied);
        assert!(!shadow.auto_allowed);
    }

    #[test]
    fn approve_pending_command_hard_blocks_destructive_and_re_evaluates_edits() {
        let mut plane = AiControlPlane::inert();
        plane.resolved_policies.insert(
            "default".to_string(),
            ai_policy::builtin_profile(Profile::Operate),
        );
        let session_id = Uuid::new_v4();
        let bridge = Arc::new(FakeHostBridge::new_auto(0, "ok"));

        // Seed a safe-looking Write pending approval ("mkdir /tmp/demo").
        {
            let mut guard = plane.agent_sessions.lock().unwrap();
            let rt = guard
                .entry(session_id)
                .or_insert_with(|| SessionAgentRuntime::new(session_id));
            rt.bridge = Some(bridge.clone());
            rt.state.pending_approval = Some(PendingCommandApproval {
                id: Uuid::new_v4(),
                tool_call_id: "tc-1".to_string(),
                command: "mkdir /tmp/demo".to_string(),
                editable_command: "mkdir /tmp/demo".to_string(),
                explanation: "Create temp directory".to_string(),
                impact: "Creates a folder".to_string(),
                rollback: "rmdir /tmp/demo".to_string(),
                risk_tags: vec!["write".to_string()],
                risk_level: "medium".to_string(),
                is_destructive_or_denied: false,
                reason: "Ask".to_string(),
            });
        }

        // Editing the pending command into a destructive command MUST be caught & refused on execute!
        let err = plane
            .approve_pending_command(session_id, Some("rm -rf /".to_string()), true)
            .expect_err("destructive edited command must be blocked from execution");
        assert!(err.to_string().contains("destructive or denied"));
        assert!(bridge.sent_commands().is_empty());

        let state = plane.agent_session_state(session_id);
        assert!(
            state
                .pending_approval
                .as_ref()
                .is_some_and(|p| p.is_destructive_or_denied)
        );

        // Insert-only (`execute: false`) is allowed even when destructive/denied!
        let eval = plane
            .approve_pending_command(session_id, Some("rm -rf /".to_string()), false)
            .expect("insert-only should succeed without executing");
        assert!(eval.is_destructive_or_denied);
        assert!(bridge.sent_commands().is_empty());
        assert!(
            plane
                .agent_session_state(session_id)
                .pending_approval
                .is_none()
        );
    }

    #[test]
    fn fallback_json_parser_handles_fenced_plain_and_tool_shapes() {
        let fenced = "Here is the diagnostic command:\n```json\n{\"command\": \"df -hT\", \"explanation\": \"Check disk usage\"}\n```";
        let tc = extract_fallback_tool_call(fenced).expect("should parse fenced command JSON");
        assert_eq!(tc.name, "run_terminal_command");
        assert_eq!(tc.arguments["command"], "df -hT");

        let explicit = r#"{"tool": "read_terminal_screen", "arguments": {"lines": 40}}"#;
        let tc2 = extract_fallback_tool_call(explicit).expect("should parse explicit tool JSON");
        assert_eq!(tc2.name, "read_terminal_screen");
        assert_eq!(tc2.arguments["lines"], 40);

        let prose = "No JSON tool call here, just a plain explanation.";
        assert!(extract_fallback_tool_call(prose).is_none());

        let empty_cmd = r#"{"command": "   ", "explanation": "bad"}"#;
        assert!(extract_fallback_tool_call(empty_cmd).is_none());
    }

    #[test]
    fn context_builder_redacts_vault_secrets_and_active_byok_key() {
        let vault = vec!["super-vault-secret-999".to_string()];
        let byok = Some("sk-live-secret-byok-key-1234567890");
        let (prompt, summary) = build_agent_context_prompt(
            "prod-web-01",
            Some("/etc/nginx"),
            Some("TOKEN=super-vault-secret-999 and key sk-live-secret-byok-key-1234567890"),
            None,
            "normal output",
            ShellRunState::Prompt,
            &vault,
            byok,
        );
        assert_eq!(summary.source, "selection");
        assert!(summary.redacted_count >= 2);
        assert!(!prompt.contains("super-vault-secret-999"));
        assert!(!prompt.contains("sk-live-secret-byok-key-1234567890"));
    }

    #[test]
    fn human_priority_pause_stops_current_session_but_ignores_dedicated_other() {
        let plane = AiControlPlane::inert();
        let session_a = Uuid::new_v4();
        let session_b = Uuid::new_v4();

        {
            let mut guard = plane.agent_sessions.lock().unwrap();
            let rt_a = guard
                .entry(session_a)
                .or_insert_with(|| SessionAgentRuntime::new(session_a));
            rt_a.state.busy = true;
            rt_a.state.target = AgentTarget::CurrentSession;
            rt_a.state
                .entries
                .push(AgentEntry::new(AgentEntryKind::CommandStep {
                    command: "tail -f /var/log/syslog".to_string(),
                    status: CommandStepStatus::Running,
                    exit_code: None,
                    output_tail: String::new(),
                    risk_tags: vec!["read".to_string()],
                    risk_level: "low".to_string(),
                }));

            let rt_b = guard
                .entry(session_b)
                .or_insert_with(|| SessionAgentRuntime::new(session_b));
            rt_b.state.busy = true;
            rt_b.state.target = AgentTarget::DedicatedAgentSession(Some(Uuid::new_v4()));
        }

        assert!(plane.notify_human_keystroke(session_a));
        let st_a = plane.agent_session_state(session_a);
        assert!(!st_a.busy);
        assert!(st_a.paused_by_human);
        assert!(st_a.entries.iter().any(|e| matches!(
            &e.kind,
            AgentEntryKind::Notice { text, is_warning: true }
                if text.contains("because you typed")
        )));
        assert!(st_a.entries.iter().any(|e| matches!(
            &e.kind,
            AgentEntryKind::CommandStep {
                status: CommandStepStatus::Paused,
                ..
            }
        )));

        // Typing while the agent is only thinking/streaming (no Running command step) MUST NOT pause it.
        let session_c = Uuid::new_v4();
        {
            let mut guard = plane.agent_sessions.lock().unwrap();
            let rt_c = guard
                .entry(session_c)
                .or_insert_with(|| SessionAgentRuntime::new(session_c));
            rt_c.state.busy = true;
            rt_c.state.target = AgentTarget::CurrentSession;
            rt_c.state
                .entries
                .push(AgentEntry::new(AgentEntryKind::AssistantText {
                    text: "Thinking…".to_string(),
                    reasoning: String::new(),
                    streaming: true,
                    offline: false,
                }));
        }
        assert!(!plane.notify_human_keystroke(session_c));
        assert!(plane.agent_session_state(session_c).busy);

        // Typing in session_b does NOT pause rt_b because rt_b targets a separate dedicated session.
        assert!(!plane.notify_human_keystroke(session_b));
        assert!(plane.agent_session_state(session_b).busy);
    }

    #[test]
    fn six_step_readonly_cap_pauses_on_seventh_command() {
        let plane = AiControlPlane::inert();
        let session_id = Uuid::new_v4();
        let operate = ai_policy::builtin_profile(Profile::Operate);
        let bridge = FakeHostBridge::new_auto(0, "ok-line\n");
        let call_counter = Arc::new(AtomicUsize::new(0));
        let counter_for_llm = Arc::clone(&call_counter);

        let mock_llm: Box<LlmStreamFn> =
            Box::new(move |_msgs, _tools, _opts, _cancel, on_event| {
                let n = counter_for_llm.fetch_add(1, Ordering::SeqCst) + 1;
                let tc = AgentToolCall {
                    id: format!("tc-{n}"),
                    name: "run_terminal_command".to_string(),
                    arguments: json!({
                        "command": format!("uptime # step {n}"),
                        "explanation": format!("Read-only check {n}")
                    }),
                };
                on_event(AgentStreamEvent::TextDelta(format!("Checking step {n}")));
                on_event(AgentStreamEvent::Done {
                    full_text: format!("Checking step {n}"),
                    tool_calls: vec![tc],
                });
                Ok(())
            });

        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut guard = plane.agent_sessions.lock().unwrap();
            let rt = guard
                .entry(session_id)
                .or_insert_with(|| SessionAgentRuntime::new(session_id));
            rt.turn_gen = 1;
            rt.state.busy = true;
            rt.state.history.push(AgentMessage {
                role: AgentRole::User,
                content: "check server health".to_string(),
                tool_calls: Vec::new(),
                tool_call_id: None,
                tool_name: None,
            });
        }

        let fast_timings = ExecTimings {
            timeout: Duration::from_secs(2),
            poll_interval: Duration::from_millis(5),
            stability_window: Duration::from_millis(20),
        };

        run_agent_loop(
            &plane.agent_sessions,
            &plane.bus,
            session_id,
            session_id,
            1,
            &cancel,
            &operate,
            ResponseVerbosity::Concise,
            &[],
            &bridge,
            mock_llm.as_ref(),
            fast_timings,
        );

        let state = plane.agent_session_state(session_id);
        assert_eq!(bridge.sent_commands().len(), MAX_AUTO_READONLY_STEPS);
        assert_eq!(state.consecutive_readonly_steps, MAX_AUTO_READONLY_STEPS);
        assert!(!state.busy);
        let pending = state
            .pending_approval
            .expect("7th read-only command must pause for approval");
        assert!(pending.reason.contains("step limit"));
        assert!(!pending.is_destructive_or_denied);
    }

    #[test]
    fn cross_session_isolation_and_markdown_export() {
        let plane = AiControlPlane::inert();
        let session_1 = Uuid::new_v4();
        let session_2 = Uuid::new_v4();

        plane.set_agent_verbosity(session_1, ResponseVerbosity::Detailed);
        plane.set_agent_target(
            session_2,
            AgentTarget::DedicatedAgentSession(Some(session_1)),
        );

        {
            let mut guard = plane.agent_sessions.lock().unwrap();
            let rt1 = guard.get_mut(&session_1).unwrap();
            rt1.state.context_summary = Some(AgentContextSummary {
                host_label: "prod-db-01".to_string(),
                cwd: Some("/var/lib/postgresql".to_string()),
                source: "OSC 133 error".to_string(),
                redacted_count: 1,
                shell_state: ShellRunState::Prompt,
            });
            rt1.state
                .entries
                .push(AgentEntry::new(AgentEntryKind::UserPrompt {
                    text: "Why did postgres fail?".to_string(),
                    action: QuickAiAction::FixLastError,
                }));
            rt1.state
                .entries
                .push(AgentEntry::new(AgentEntryKind::AssistantText {
                    text: "**Summary:** Disk full on /var.".to_string(),
                    reasoning: "Checked df output".to_string(),
                    streaming: false,
                    offline: false,
                }));
            rt1.state
                .entries
                .push(AgentEntry::new(AgentEntryKind::CommandStep {
                    command: "df -h /var".to_string(),
                    status: CommandStepStatus::Completed,
                    exit_code: Some(0),
                    output_tail: "/dev/sda1 100% /var".to_string(),
                    risk_tags: vec!["read".to_string()],
                    risk_level: "low".to_string(),
                }));
        }

        // Session 2 must NOT see any of session 1's entries or settings.
        let s1 = plane.agent_session_state(session_1);
        let s2 = plane.agent_session_state(session_2);
        assert_eq!(s1.entries.len(), 3);
        assert!(s2.entries.is_empty());
        assert_eq!(s1.verbosity, ResponseVerbosity::Detailed);
        assert_eq!(s2.verbosity, ResponseVerbosity::Concise);

        let md = plane.export_thread_markdown(session_1);
        assert!(md.contains("prod-db-01"));
        assert!(md.contains("Why did postgres fail?"));
        assert!(md.contains("```sh\ndf -h /var\n```"));
        assert!(md.contains("<summary>Reasoning</summary>"));
        assert!(
            !plane
                .export_thread_markdown(session_2)
                .contains("prod-db-01")
        );
    }

    #[test]
    fn reframe_cancels_pending_approval_and_preserves_valid_tool_history() {
        let plane = AiControlPlane::inert();
        let session_id = Uuid::new_v4();
        {
            let mut guard = plane.agent_sessions.lock().unwrap();
            let rt = guard
                .entry(session_id)
                .or_insert_with(|| SessionAgentRuntime::new(session_id));
            rt.state.history.push(AgentMessage {
                role: AgentRole::Assistant,
                content: "Let me restart nginx.".to_string(),
                tool_calls: vec![AgentToolCall {
                    id: "tc-restart".to_string(),
                    name: "run_terminal_command".to_string(),
                    arguments: json!({ "command": "systemctl restart nginx" }),
                }],
                tool_call_id: None,
                tool_name: None,
            });
            rt.state.pending_approval = Some(PendingCommandApproval {
                id: Uuid::new_v4(),
                tool_call_id: "tc-restart".to_string(),
                command: "systemctl restart nginx".to_string(),
                editable_command: "systemctl restart nginx".to_string(),
                explanation: "Restart nginx".to_string(),
                impact: "Restarts nginx".to_string(),
                rollback: "Start nginx".to_string(),
                risk_tags: vec!["service-change".to_string()],
                risk_level: "medium".to_string(),
                is_destructive_or_denied: false,
                reason: "Ask".to_string(),
            });
        }

        plane.reframe_pending_command(
            session_id,
            "Just check disk space instead without restarting anything".to_string(),
        );

        // Wait briefly for the offline reframe thread to finish.
        for _ in 0..40 {
            if !plane.agent_session_state(session_id).busy {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }

        let state = plane.agent_session_state(session_id);
        assert!(
            state
                .history
                .iter()
                .any(|m| m.role == AgentRole::Tool
                    && m.tool_call_id.as_deref() == Some("tc-restart"))
        );
        assert!(
            state
                .entries
                .iter()
                .any(|e| matches!(&e.kind, AgentEntryKind::AssistantText { offline: true, .. }))
        );
    }

    #[test]
    fn llm_backend_label_identifies_lm_studio() {
        let mut plane = AiControlPlane::inert();
        plane.llm_backend = Some(LlmBackend::OpenAiCompatible {
            endpoint: "http://127.0.0.1:1234/v1".to_string(),
            model: "qwen2.5-coder-7b".to_string(),
            api_key_env: String::new(),
        });
        assert_eq!(plane.llm_backend_label(), "LM Studio · qwen2.5-coder-7b");

        plane.cancel_synthesis();
        plane.cancel_models();
        let synth = plane.synthesis_state();
        assert!(!synth.synth_busy);
        assert!(!synth.models_busy);
        assert_eq!(synth.synth_gen, 1);
        assert_eq!(synth.models_gen, 1);
    }

    #[test]
    fn per_session_model_override_is_isolated_and_falls_back_cleanly() {
        use bayesian_ssh::services::ai::synthesis::{LlmProfile, make_profile_id};

        let mut plane = AiControlPlane::inert();
        let ollama = LlmProfile {
            id: make_profile_id("Local Ollama", "http://127.0.0.1:11434"),
            label: "Local Ollama".to_string(),
            backend: LlmBackend::Ollama {
                endpoint: "http://127.0.0.1:11434".to_string(),
                model: "llama3.2".to_string(),
            },
            models: vec!["llama3.2".to_string(), "qwen3:8b".to_string()],
        };
        let anthropic = LlmProfile {
            id: make_profile_id("Anthropic", "https://api.anthropic.com/v1"),
            label: "Anthropic".to_string(),
            backend: LlmBackend::Anthropic {
                endpoint: "https://api.anthropic.com/v1".to_string(),
                model: "claude-sonnet-4-5".to_string(),
                api_key_env: "ANTHROPIC_API_KEY".to_string(),
            },
            models: vec![
                "claude-sonnet-4-5".to_string(),
                "claude-opus-4-1".to_string(),
            ],
        };
        plane.llm_profiles = vec![ollama.clone(), anthropic.clone()];
        plane.active_llm_profile_id = Some(ollama.id.clone());
        plane.llm_backend = Some(ollama.backend.clone());

        let session_a = Uuid::new_v4();
        let session_b = Uuid::new_v4();
        let session_c = Uuid::new_v4();

        // Session A overrides both profile and model; Session B overrides model only; Session C uses global.
        plane.set_session_model_override(
            session_a,
            Some(anthropic.id.clone()),
            Some("claude-opus-4-1".to_string()),
        );
        plane.set_session_model_override(session_b, None, Some("qwen3:8b".to_string()));

        assert_eq!(
            plane.effective_backend_for_session(session_a),
            Some(anthropic.backend.with_model("claude-opus-4-1"))
        );
        assert_eq!(
            plane.effective_label_for_session(session_a),
            "Anthropic · claude-opus-4-1"
        );

        assert_eq!(
            plane.effective_backend_for_session(session_b),
            Some(ollama.backend.with_model("qwen3:8b"))
        );
        assert_eq!(
            plane.effective_label_for_session(session_b),
            "Local Ollama · qwen3:8b"
        );

        assert_eq!(
            plane.effective_backend_for_session(session_c),
            Some(ollama.backend.clone())
        );
        assert_eq!(
            plane.effective_label_for_session(session_c),
            "Local Ollama · llama3.2"
        );

        // Clearing thread messages preserves per-session model override.
        plane.clear_agent_session(session_a);
        let state_a = plane.agent_session_state(session_a);
        assert_eq!(
            state_a.profile_override_id.as_deref(),
            Some(anthropic.id.as_str())
        );
        assert_eq!(state_a.model_override.as_deref(), Some("claude-opus-4-1"));

        // Clearing override returns session A to the global active profile.
        plane.set_session_model_override(session_a, None, None);
        assert_eq!(
            plane.effective_backend_for_session(session_a),
            Some(ollama.backend.clone())
        );
        assert_eq!(
            plane.effective_label_for_session(session_a),
            "Local Ollama · llama3.2"
        );

        // Legacy fallback when no profiles exist.
        plane.llm_profiles.clear();
        plane.active_llm_profile_id = None;
        let legacy = LlmBackend::OpenAiCompatible {
            endpoint: "http://127.0.0.1:1234/v1".to_string(),
            model: "qwen2.5-coder-7b".to_string(),
            api_key_env: String::new(),
        };
        plane.llm_backend = Some(legacy.clone());
        assert_eq!(plane.effective_backend_for_session(session_c), Some(legacy));
        assert_eq!(
            plane.effective_label_for_session(session_c),
            "LM Studio · qwen2.5-coder-7b"
        );
    }
}
