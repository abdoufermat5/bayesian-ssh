//! Internal redaction, truncation, history, and timeline entry helpers for the session agent.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bayesian_ssh::services::ai::synthesis::{
    AgentMessage, AgentRole, redact_for_llm, strip_ansi_escapes,
};
use uuid::Uuid;

use super::types::{
    AgentEntry, AgentEntryKind, CommandEvaluation, CommandExecOutcome, CommandStepStatus,
    MAX_TOOL_OUTPUT_CHARS, SessionAgentRuntime,
};

pub(super) fn collect_secrets(
    vault_secrets: &[String],
    extra_api_key: Option<&str>,
) -> Vec<String> {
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

pub(super) fn redact_clean(raw: &str, secrets: &[String], total_redactions: &mut usize) -> String {
    let stripped = strip_ansi_escapes(raw);
    let redacted = redact_for_llm(&stripped, secrets);
    *total_redactions += redacted.total_redactions();
    redacted.text
}

pub(super) fn last_n_lines(text: &str, max_lines: usize) -> String {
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

pub(super) fn truncate_tail_chars(text: &str, max_chars: usize) -> &str {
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

pub(super) fn extract_new_output(baseline: &str, current: &str) -> String {
    if baseline.is_empty() {
        return current.to_string();
    }
    if let Some(suffix) = current.strip_prefix(baseline) {
        return suffix.trim_start_matches(['\r', '\n']).to_string();
    }
    current.to_string()
}

pub(super) fn format_tool_exec_result(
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

pub(super) fn upsert_system_message(history: &mut Vec<AgentMessage>, content: String) {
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

pub(super) fn push_tool_message(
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

pub(super) fn is_active_gen(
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

pub(super) fn append_assistant_delta(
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

pub(super) fn finish_assistant_entry(entries: &mut [AgentEntry], entry_id: Uuid, final_text: &str) {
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

pub(super) fn finalize_streaming_entries(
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

pub(super) fn update_command_step(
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
