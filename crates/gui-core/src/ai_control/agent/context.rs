//! Redacted terminal context assembly, system prompt construction, and tool specifications.

use bayesian_ssh::services::ai::synthesis::AgentToolSpec;
use serde_json::json;

use super::helpers::{collect_secrets, last_n_lines, redact_clean, truncate_tail_chars};
use super::types::{
    AgentContextSummary, MAX_AUTO_READONLY_STEPS, MAX_CONTEXT_SNIPPET_CHARS, ResponseVerbosity,
};
use crate::osc::{CommandBlock, ShellRunState};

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
