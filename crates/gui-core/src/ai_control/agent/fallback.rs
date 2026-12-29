//! Fallback JSON tool-call extractor for models that emit JSON in plain text.

use bayesian_ssh::services::ai::synthesis::{AgentToolCall, extract_json_object};
use serde_json::{Value, json};
use uuid::Uuid;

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
