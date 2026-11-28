//! Ephemeral loopback-only tunnel tools: `open_tunnel` and `close_tunnel`.

use super::convert::to_value;
use super::inputs::{CloseTunnelArgs, OpenTunnelArgs};
use super::outputs::{CloseTunnelOut, OpenTunnelOut};
use crate::services::ai::mcp::context::{RunContext, ToolError, ToolResult};
use crate::services::ai::mcp::tunnels::{ActiveTunnel, LOOPBACK_BIND, MAX_ACTIVE_TUNNELS};
use crate::services::ai::mcp::util::{now_rfc3339, sha256_hex, short_id};
use crate::services::ai::types::{HostFacts, Profile, ToolName};
use serde_json::json;
use std::sync::Arc;

/// Validate `remote_host` as a hostname or IP literal (no whitespace, control chars, or shell metacharacters).
fn valid_remote_host(raw: &str) -> Result<String, ToolError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 255 {
        return Err(ToolError::Invalid(
            "remote_host must be between 1 and 255 characters".into(),
        ));
    }
    let valid = trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_'));
    if !valid {
        return Err(ToolError::Invalid(format!(
            "remote_host '{trimmed}' contains invalid characters"
        )));
    }
    Ok(trimmed.to_string())
}

pub(super) async fn open_tunnel(ctx: &Arc<RunContext>, a: OpenTunnelArgs) -> ToolResult {
    let remote_host = valid_remote_host(&a.remote_host)?;
    if a.remote_port == 0 {
        return Err(ToolError::Invalid(
            "remote_port must be between 1 and 65535".into(),
        ));
    }

    let pre_call = ctx.new_call(
        ToolName::OpenTunnel,
        Some(&a.host),
        None,
        None,
        json!({
            "host": a.host,
            "bind_host": LOOPBACK_BIND,
            "remote_host": remote_host,
            "remote_port": a.remote_port,
        }),
    );

    // Defense-in-depth gating (also enforced by DefaultPolicyEngine).
    if ctx.policy.profile == Profile::Observe {
        return Err(ctx.deny_call(
            &pre_call,
            "profile.observe: the observe profile cannot change anything or open tunnels",
        ));
    }
    if !ctx.policy.allow_tunnels {
        return Err(ctx.deny_call(
            &pre_call,
            "policy.allow_tunnels: tunnels are disabled in this policy (set allow_tunnels: true to opt in)",
        ));
    }
    if ctx.active_tunnel_count() >= MAX_ACTIVE_TUNNELS {
        return Err(ctx.deny_call(
            &pre_call,
            &format!(
                "tunnel limit reached: at most {MAX_ACTIVE_TUNNELS} active tunnels per run (close an existing tunnel first)"
            ),
        ));
    }

    let conn = ctx.resolve_host(&a.host).await?;
    let facts = ctx.facts(&conn).await;
    let call = ctx.new_call(
        ToolName::OpenTunnel,
        Some(&conn.name),
        None,
        None,
        json!({
            "host": conn.name,
            "bind_host": LOOPBACK_BIND,
            "remote_host": remote_host,
            "remote_port": a.remote_port,
        }),
    );
    ctx.authorize(&call, None, &facts).await?;

    let opened = ctx
        .deps
        .tunnels
        .open_local(&conn, &remote_host, a.remote_port)
        .await
        .map_err(|e| ToolError::Failed(format!("{}: open_tunnel: {e:#}", conn.name)))?;

    let tunnel_id = format!("tun-{}", short_id());
    let local_port = opened.local_port;
    let active = ActiveTunnel::new(
        tunnel_id.clone(),
        conn.name.clone(),
        local_port,
        remote_host.clone(),
        a.remote_port,
        now_rfc3339(),
        opened.cancel_tx,
    );
    let active_tunnels = ctx.register_tunnel(active)?;

    let local_addr = format!("{LOOPBACK_BIND}:{local_port}");
    ctx.emit_result(
        &call,
        None,
        sha256_hex(format!("{tunnel_id}:{local_addr}->{remote_host}:{}", a.remote_port).as_bytes()),
        Vec::new(),
        None,
    );

    to_value(OpenTunnelOut {
        tunnel_id,
        host: conn.name,
        bind_host: LOOPBACK_BIND.into(),
        local_port,
        local_addr,
        remote_host,
        remote_port: a.remote_port,
        active_tunnels,
        max_tunnels: MAX_ACTIVE_TUNNELS,
    })
}

pub(super) async fn close_tunnel(ctx: &Arc<RunContext>, a: CloseTunnelArgs) -> ToolResult {
    let tunnel_id = a.tunnel_id.trim().to_string();
    if tunnel_id.is_empty() {
        return Err(ToolError::Invalid("tunnel_id must not be empty".into()));
    }
    let call = ctx.new_call(
        ToolName::CloseTunnel,
        None,
        None,
        None,
        json!({ "tunnel_id": tunnel_id }),
    );
    if ctx.policy.profile == Profile::Observe {
        return Err(ctx.deny_call(
            &call,
            "profile.observe: the observe profile cannot change anything or open tunnels",
        ));
    }
    if !ctx.policy.allow_tunnels {
        return Err(ctx.deny_call(
            &call,
            "policy.allow_tunnels: tunnels are disabled in this policy (set allow_tunnels: true to opt in)",
        ));
    }
    ctx.authorize(&call, None, &HostFacts::default()).await?;

    let active_tunnels = ctx.close_tunnel(&tunnel_id)?;
    ctx.emit_result(
        &call,
        None,
        sha256_hex(format!("closed:{tunnel_id}").as_bytes()),
        Vec::new(),
        None,
    );

    to_value(CloseTunnelOut {
        tunnel_id,
        status: "closed".into(),
        active_tunnels,
    })
}
