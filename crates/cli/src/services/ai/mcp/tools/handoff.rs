//! `handoff_session`: hand off an investigation to the human operator via audit + AI IPC.

use super::convert::to_value;
use super::exec::MAX_COMMAND_BYTES;
use super::inputs::HandoffSessionArgs;
use super::outputs::HandoffOut;
use crate::services::ai::ipc::HandoffPayload;
use crate::services::ai::mcp::context::{RunContext, ToolError, ToolResult};
use crate::services::ai::mcp::util::{now_rfc3339, sha256_hex, short_id};
use crate::services::ai::types::ToolName;
use std::sync::Arc;

/// Maximum summary length accepted for a session handoff.
const MAX_SUMMARY_BYTES: usize = 4 * 1024;

pub(super) async fn handoff_session(ctx: &Arc<RunContext>, a: HandoffSessionArgs) -> ToolResult {
    let summary = a.summary.trim().to_string();
    if summary.is_empty() {
        return Err(ToolError::Invalid("summary must not be empty".into()));
    }
    if summary.len() > MAX_SUMMARY_BYTES || summary.contains('\0') {
        return Err(ToolError::Invalid(format!(
            "summary must be at most {MAX_SUMMARY_BYTES} bytes and contain no NUL characters"
        )));
    }
    let cwd = match a.cwd.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => Some(ctx.clean_path(raw)?),
        None => None,
    };
    let suggested_command = match a
        .suggested_command
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(cmd) => {
            if cmd.len() > MAX_COMMAND_BYTES || cmd.contains('\0') {
                return Err(ToolError::Invalid(format!(
                    "suggested_command is longer than {MAX_COMMAND_BYTES} bytes or contains NUL"
                )));
            }
            Some(cmd.to_string())
        }
        None => None,
    };

    let conn = ctx.resolve_host(&a.host).await?;
    let facts = ctx.host_facts_local(&conn);
    let handoff_id = format!("handoff-{}", short_id());
    let payload = HandoffPayload {
        handoff_id: handoff_id.clone(),
        run_id: ctx.run_id.clone(),
        host: conn.name.clone(),
        summary: summary.clone(),
        cwd: cwd.clone(),
        suggested_command: suggested_command.clone(),
        created_at: now_rfc3339(),
    };
    let args = serde_json::to_value(&payload)
        .map_err(|e| ToolError::Failed(format!("serialize handoff payload: {e}")))?;
    let call = ctx.new_call(
        ToolName::HandoffSession,
        Some(&conn.name),
        suggested_command.clone(),
        cwd.clone(),
        args,
    );

    // `sent` only when a desktop or watcher has subscribed to the event stream.
    // A Hello-only control connection (`bssh ai approve`, `status`, `stop`) is not enough.
    let delivered = ctx.has_event_subscribers();
    // Enforces host scope, writes the signed `AiEvent::Call` audit entry, and broadcasts
    // over the AI IPC control socket (`ServerMsg::Event`) to connected subscribers.
    ctx.authorize(&call, None, &facts).await?;

    let payload_json = serde_json::to_string(&payload).unwrap_or_default();
    ctx.emit_result(
        &call,
        None,
        sha256_hex(payload_json.as_bytes()),
        Vec::new(),
        None,
    );

    let status = if delivered { "sent" } else { "logged" };
    let note = if delivered {
        "Handoff delivered to the subscribed bssh Desktop app / watcher. The suggested command is pre-filled for the operator and is never auto-executed."
    } else {
        "Handoff recorded in the signed audit log (no subscribed Desktop app or watcher). Tell the operator the summary and suggested command."
    };

    to_value(HandoffOut {
        status: status.into(),
        handoff_id,
        host: conn.name,
        summary,
        cwd,
        suggested_command,
        note: note.into(),
    })
}
