//! Markdown thread formatter for exporting a session's assistant conversation.

use super::types::{AgentEntryKind, SessionAgentState};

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
