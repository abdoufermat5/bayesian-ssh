//! Terminal session host bridge and context-chip formatting helpers for the AI Assistant.

use bssh_gui_core::ai_control::{AgentContextSummary, AgentHostBridge, QuickAiAction};
use bssh_gui_core::osc::{CommandBlock, ShellRunState};
use bssh_gui_core::terminal::{SessionManager, TerminalSessionSummary};
use uuid::Uuid;

pub(super) struct SessionManagerBridge {
    pub(super) sessions: SessionManager,
}

impl AgentHostBridge for SessionManagerBridge {
    fn send_command(&self, session_id: Uuid, command: &str) -> anyhow::Result<()> {
        let safe = bssh_gui_core::app_core::AppCore::sanitize_shell_prefill(command);
        if safe.is_empty() {
            anyhow::bail!("empty sanitized command");
        }
        let mut line = safe;
        line.push('\n');
        self.sessions.write_input(session_id, line.as_bytes())
    }

    fn read_tail(&self, session_id: Uuid, max_lines: usize) -> String {
        self.sessions.tail_lines(session_id, max_lines)
    }

    fn read_osc_state(&self, session_id: Uuid) -> ShellRunState {
        self.sessions.shell_state(session_id)
    }

    fn get_block_count(&self, session_id: Uuid) -> usize {
        self.sessions.block_count(session_id)
    }

    fn get_last_block(&self, session_id: Uuid) -> Option<CommandBlock> {
        self.sessions.last_command_block(session_id)
    }
}

pub(super) const QUICK_ACTIONS: [(QuickAiAction, &str, &str); 5] = [
    (QuickAiAction::ExplainSelection, "Expliquer", "search"),
    (
        QuickAiAction::GenerateCommand,
        "Générer commande",
        "terminal",
    ),
    (QuickAiAction::FixLastError, "Corriger erreur", "zap"),
    (QuickAiAction::SummarizeLogs, "Résumer logs", "clock"),
    (QuickAiAction::Ask, "Question libre", "cpu"),
];

pub(super) fn quick_action_default_prompt(action: QuickAiAction) -> &'static str {
    match action {
        QuickAiAction::ExplainSelection => "Explain the selected terminal output",
        QuickAiAction::GenerateCommand => "Generate a safe shell command for this host",
        QuickAiAction::FixLastError => "Diagnose and fix the last failed command",
        QuickAiAction::SummarizeLogs => "Summarize the recent terminal logs and anomalies",
        QuickAiAction::Ask => "What is the current state of this session?",
    }
}

pub(super) fn format_context_chip(ctx: &AgentContextSummary, has_selection: bool) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(4);
    if !ctx.host_label.trim().is_empty() {
        parts.push(ctx.host_label.clone());
    }
    if let Some(ref cwd) = ctx.cwd
        && !cwd.trim().is_empty()
    {
        let short = if cwd.chars().count() > 28 {
            let tail: String = cwd
                .chars()
                .rev()
                .take(26)
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            format!("…{tail}")
        } else {
            cwd.clone()
        };
        parts.push(short);
    }
    if has_selection {
        parts.push("sélection".to_string());
    } else if !ctx.source.trim().is_empty() {
        parts.push(ctx.source.clone());
    }
    if ctx.redacted_count > 0 {
        parts.push(format!("{} secrets masqués", ctx.redacted_count));
    } else {
        parts.push("0 secrets masqués".to_string());
    }
    parts.join(" · ")
}

pub(super) fn fallback_context_summary(
    session: Option<&TerminalSessionSummary>,
    has_selection: bool,
) -> AgentContextSummary {
    let (host_label, cwd, source) = match session {
        Some(s) => (
            s.title.clone(),
            s.cwd.clone(),
            if has_selection {
                "sélection".to_string()
            } else if s.last_error_block.is_some() {
                "OSC 133".to_string()
            } else {
                "tail".to_string()
            },
        ),
        None => ("aucune session".to_string(), None, "—".to_string()),
    };
    AgentContextSummary {
        host_label,
        cwd,
        source,
        redacted_count: 0,
        shell_state: ShellRunState::Idle,
    }
}
