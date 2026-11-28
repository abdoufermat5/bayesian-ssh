//! Rendering of a tool outcome into MCP `CallToolResult` content.

use super::change::{
    render_access, render_apply, render_edit_file, render_pending, render_propose, render_undo,
    render_wait_approval,
};
use super::error::render_tool_error;
use super::exec::{
    render_exec_out, render_read_file, render_run_many, render_search_logs, render_service,
};
use super::hosts::{render_host_info, render_list_hosts, render_status};
use super::observe::{format_clean_value, render_observe};
use crate::services::ai::mcp::context::ToolError;
use crate::services::ai::mcp::util::random_fence_tag;
use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::Value;

/// Render a successful tool JSON result into plain, human-readable text.
pub fn render_tool_result(tool: &str, v: &Value) -> String {
    // Any tool may answer a call that needs a human with the pending envelope.
    if v["status"].as_str() == Some("pending") && v.get("request_id").is_some() {
        return render_pending(v);
    }
    let tag = random_fence_tag();
    match tool {
        "run_readonly" | "run" => {
            let host = v["host"].as_str().unwrap_or("-");
            render_exec_out(host, v, &tag)
        }
        "service" => render_service(v, &tag),
        "run_many" => render_run_many(v, &tag),
        "read_file" => render_read_file(v, &tag),
        "search_logs" => render_search_logs(v, &tag),
        "observe" => render_observe(v, &tag),
        "list_hosts" => render_list_hosts(v),
        "host_info" => render_host_info(v, &tag),
        "status" => render_status(v),
        "propose_change" => render_propose(v),
        "apply_change" => render_apply(v, &tag),
        "edit_file" => render_edit_file(v),
        "undo" => render_undo(v, &tag),
        "request_access" => render_access(v),
        "wait_approval" => render_wait_approval(v),
        "handoff_session" => {
            let status = v["status"].as_str().unwrap_or("logged");
            let id = v["handoff_id"].as_str().unwrap_or("-");
            let host = v["host"].as_str().unwrap_or("-");
            let note = v["note"].as_str().unwrap_or("");
            format!("Handoff {id} on {host} ({status}).\n{note}")
        }
        "fetch_artifact" => {
            let host = v["host"].as_str().unwrap_or("-");
            let remote = v["remote_path"].as_str().unwrap_or("");
            let local = v["path"].as_str().unwrap_or("");
            let bytes = v["bytes"].as_u64().unwrap_or(0);
            let sha = v["sha256"].as_str().unwrap_or("");
            format!("Fetched {host}:{remote} -> {local} ({bytes} bytes, sha256 {sha}).")
        }
        "push_file" => {
            let change_id = v["change_id"].as_str().unwrap_or("-");
            let host = v["host"].as_str().unwrap_or("-");
            let remote = v["remote_path"].as_str().unwrap_or("");
            let bytes = v["bytes"].as_u64().unwrap_or(0);
            format!(
                "Pushed {bytes} bytes to {host}:{remote}\nTo roll back, call undo with change_id '{change_id}'."
            )
        }
        "open_tunnel" => {
            let id = v["tunnel_id"].as_str().unwrap_or("-");
            let host = v["host"].as_str().unwrap_or("-");
            let local_addr = v["local_addr"].as_str().unwrap_or("127.0.0.1");
            let rhost = v["remote_host"].as_str().unwrap_or("");
            let rport = v["remote_port"].as_u64().unwrap_or(0);
            format!(
                "Opened loopback tunnel {id} via {host}: {local_addr} -> {rhost}:{rport}."
            )
        }
        "close_tunnel" => {
            let id = v["tunnel_id"].as_str().unwrap_or("-");
            let active = v["active_tunnels"].as_u64().unwrap_or(0);
            format!("Closed tunnel {id} ({active} active remaining).")
        }
        "list_snippets" => {
            let count = v["count"].as_u64().unwrap_or(0);
            if count == 0 {
                "no saved snippets".to_string()
            } else {
                let mut lines = Vec::new();
                if let Some(arr) = v["snippets"].as_array() {
                    for s in arr {
                        let name = s["name"].as_str().unwrap_or("-");
                        let risk = s["risk"].as_str().unwrap_or("readonly");
                        let desc = s["description"].as_str().unwrap_or("");
                        if desc.is_empty() {
                            lines.push(format!("{name} · {risk}"));
                        } else {
                            lines.push(format!("{name} · {risk} · {desc}"));
                        }
                    }
                }
                lines.join("\n")
            }
        }
        _ => {
            if v.get("untrusted_data").is_some() {
                render_observe(v, &tag)
            } else if v.get("bytes_returned").is_some() {
                render_read_file(v, &tag)
            } else if v.get("hosts").is_some() && v.get("count").is_some() {
                render_list_hosts(v)
            } else if v.get("results").is_some() && v.get("count").is_some() {
                render_run_many(v, &tag)
            } else if v.get("status").is_some() && v.get("failed_step").is_some() {
                render_undo(v, &tag)
            } else if v.get("change_id").is_some() && v.get("steps").is_some() {
                render_propose(v)
            } else if v.get("unit").is_some() && v.get("action").is_some() {
                render_service(v, &tag)
            } else if v.get("untrusted_output").is_some() {
                let host = v["host"].as_str().unwrap_or("-");
                render_exec_out(host, v, &tag)
            } else if v.get("budgets").is_some() {
                render_status(v)
            } else if v.get("expires_in_secs").is_some() {
                render_access(v)
            } else {
                format_clean_value(v)
            }
        }
    }
}

pub fn to_result(tool: &str, r: Result<serde_json::Value, ToolError>) -> CallToolResult {
    match r {
        Ok(v) => {
            let text = render_tool_result(tool, &v);
            let mut res = CallToolResult::structured(v);
            res.content = vec![ContentBlock::text(text)];
            res
        }
        Err(e) => {
            let text = render_tool_error(tool, &e);
            CallToolResult::error(vec![ContentBlock::text(text)])
        }
    }
}
