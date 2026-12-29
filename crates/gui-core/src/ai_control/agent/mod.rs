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

mod approval;
mod bridge;
mod context;
mod fallback;
mod helpers;
mod markdown;
mod offline;
mod policy;
mod runner;
mod session;
mod tool_exec;
mod turns;
mod types;

#[cfg(test)]
mod tests;

pub use context::{agent_tool_specs, build_agent_context_prompt, build_agent_system_prompt};
pub use fallback::extract_fallback_tool_call;
pub use markdown::format_thread_markdown;
pub use policy::evaluate_agent_command;
pub(crate) use types::SessionAgentRuntime;
pub use types::{
    AgentContextSummary, AgentEntry, AgentEntryKind, AgentHostBridge, AgentTarget,
    AgentTurnRequest, CommandEvaluation, CommandExecOutcome, CommandStepStatus,
    DEFAULT_COMMAND_TIMEOUT_SECS, MAX_AUTO_READONLY_STEPS, PendingCommandApproval, QuickAiAction,
    ResponseVerbosity, SessionAgentState,
};
