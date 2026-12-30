//! `bssh forward` — SSH local (`-L`) and remote (`-R`) port-forward tunnels.
//!
//! Usage:
//!   bssh forward myserver -L 8080:internal.host:80
//!   bssh forward myserver -L 0.0.0.0:5432:db.internal:5432
//!   bssh forward myserver -R 8080:127.0.0.1:3000
//!   bssh forward myserver -R 0.0.0.0:8080:127.0.0.1:3000
//!
//! Spec format (same as OpenSSH -L / -R):
//!   [bind_addr:]bind_port:target_host:target_port

use std::io::IsTerminal;
use std::process::Stdio;

use anyhow::{Context, Result, bail};
use tokio::process::Command as TokioCommand;

use crate::config::AppConfig;
use crate::models::{Connection, TunnelKind};
use crate::services::SshService;
use crate::services::auth::SSH_AUTH_SOCK;
use crate::services::transport::cloud::CloudTransport;
use crate::services::transport::subprocess_impl::{
    HopOptions, jump_proxy_command, ssh_strict_host_key_value,
};
use crate::services::transport::{ForwardHandle, TransportKind, execute_with_fallback, pick_kind};
use crate::ui::{Glyph, Style, Tone};

pub async fn execute(
    target: String,
    local: Option<String>,
    remote: Option<String>,
    config: AppConfig,
) -> Result<()> {
    match (local, remote) {
        (Some(spec), None) => execute_local(target, spec, config).await,
        (None, Some(spec)) => execute_remote(target, spec, config).await,
        (Some(_), Some(_)) => {
            bail!("cannot combine -L and -R in the same `bssh forward` invocation")
        }
        (None, None) => bail!("specify either -L <SPEC> or -R <SPEC>"),
    }
}

async fn execute_local(target: String, local: String, config: AppConfig) -> Result<()> {
    let (bind_host, bind_port, remote_host, remote_port) =
        parse_local_spec(&local).context("invalid -L spec")?;

    let ssh_service = SshService::new(config.clone())?;
    let connection =
        crate::cli::utils::resolve_connection(&ssh_service, &target, "forward", true, &config)
            .await?;
    ssh_service.confirm_pending_change(&connection)?;

    print_exposure_warning(
        TunnelKind::Local,
        &bind_host,
        bind_port,
        Some((&remote_host, remote_port)),
        &connection.name,
    );

    let kind = pick_kind(&connection, &config);
    let style = Style::stderr();
    let arrow = style.glyph(Glyph::Arrow);

    eprintln!(
        "{arrow}  Forwarding {} {arrow} {} via {} ({})",
        format_endpoint(&bind_host, bind_port),
        format_endpoint(&remote_host, remote_port),
        connection.name,
        match kind {
            TransportKind::Native => "native",
            TransportKind::Subprocess => "subprocess",
        }
    );
    eprintln!("   Press Ctrl+C to stop.\n");

    let handle = execute_with_fallback(&connection, &config, |transport| {
        let conn = connection.clone();
        let bh = bind_host.clone();
        let rh = remote_host.clone();
        Box::pin(async move {
            transport
                .forward_local(&conn, &bh, bind_port, &rh, remote_port)
                .await
        })
    })
    .await
    .map_err(|e| anyhow::anyhow!("{e}"))?;

    tokio::signal::ctrl_c().await.context("Ctrl+C handler")?;
    eprintln!("\nShutting down tunnel{}", style.glyph(Glyph::Ellipsis));
    handle.cancel().await;
    eprintln!("Done.");
    Ok(())
}

async fn execute_remote(target: String, remote: String, config: AppConfig) -> Result<()> {
    let (remote_bind, remote_port, local_host, local_port) =
        parse_remote_spec(&remote).context("invalid -R spec")?;

    let ssh_service = SshService::new(config.clone())?;
    let connection =
        crate::cli::utils::resolve_connection(&ssh_service, &target, "forward", true, &config)
            .await?;
    ssh_service.confirm_pending_change(&connection)?;

    print_exposure_warning(
        TunnelKind::Remote,
        &remote_bind,
        remote_port,
        Some((&local_host, local_port)),
        &connection.name,
    );

    let style = Style::stderr();
    let arrow = style.glyph(Glyph::Arrow);
    eprintln!(
        "{arrow}  Remote forwarding {} {arrow} {} via {} (subprocess)",
        format_endpoint(&remote_bind, remote_port),
        format_endpoint(&local_host, local_port),
        connection.name,
    );
    eprintln!("   Press Ctrl+C to stop.\n");

    let handle = spawn_remote_forward(
        &connection,
        &remote_bind,
        remote_port,
        &local_host,
        local_port,
        &config,
    )
    .await?;

    tokio::signal::ctrl_c().await.context("Ctrl+C handler")?;
    eprintln!("\nShutting down tunnel{}", style.glyph(Glyph::Ellipsis));
    handle.cancel().await;
    eprintln!("Done.");
    Ok(())
}

/// Parse `[bind_addr:]bind_port:remote_host:remote_port` into its four parts.
/// Defaults the bind address to `127.0.0.1` when omitted. Like OpenSSH,
/// IPv6 addresses may be wrapped in brackets (`[::1]:8080:[fe80::1]:80`).
pub(crate) fn parse_local_spec(spec: &str) -> Result<(String, u16, String, u16)> {
    parse_four_part_spec(spec, "[bind_addr:]bind_port:remote_host:remote_port")
}

/// Parse `[remote_bind:]remote_port:local_host:local_port` into its four parts.
/// Defaults the remote bind address to `127.0.0.1` when omitted.
pub(crate) fn parse_remote_spec(spec: &str) -> Result<(String, u16, String, u16)> {
    parse_four_part_spec(spec, "[remote_bind:]remote_port:local_host:local_port")
}

/// Parse `[bind_addr:]bind_port` for a dynamic SOCKS5 proxy (`-D`).
/// Defaults the bind address to `127.0.0.1` when omitted.
pub(crate) fn parse_dynamic_spec(spec: &str) -> Result<(String, u16)> {
    let parts = split_spec(spec)?;
    let (bind_addr, bind_port_s) = match parts.as_slice() {
        [bp] => ("127.0.0.1", *bp),
        [ba, bp] => (*ba, *bp),
        _ => bail!("expected [bind_addr:]bind_port, got '{spec}'"),
    };
    let bind_addr = unbracket(bind_addr)?;
    if bind_addr.is_empty() {
        bail!("empty bind address in '{spec}'");
    }
    let bind_port = parse_port(bind_port_s).context("invalid bind port")?;
    Ok((bind_addr.to_string(), bind_port))
}

fn parse_four_part_spec(spec: &str, expected: &str) -> Result<(String, u16, String, u16)> {
    let parts = split_spec(spec)?;
    let (bind_addr, bind_port_s, target_host, target_port_s) = match parts.as_slice() {
        [bp, th, tp] => ("127.0.0.1", *bp, *th, *tp),
        [ba, bp, th, tp] => (*ba, *bp, *th, *tp),
        _ => bail!("expected {expected}, got '{spec}'"),
    };
    let bind_addr = unbracket(bind_addr)?;
    let target_host = unbracket(target_host)?;
    if bind_addr.is_empty() {
        bail!("empty bind address in '{spec}'");
    }
    if target_host.is_empty() {
        bail!("empty target host in '{spec}'");
    }
    let bind_port = parse_port(bind_port_s).context("invalid bind port")?;
    let target_port = parse_port(target_port_s).context("invalid target port")?;
    Ok((
        bind_addr.to_string(),
        bind_port,
        target_host.to_string(),
        target_port,
    ))
}

/// Split on `:` except inside `[...]` (bracketed IPv6 literals).
fn split_spec(spec: &str) -> Result<Vec<&str>> {
    let mut parts = Vec::new();
    let mut depth = 0u32;
    let mut start = 0;
    for (i, c) in spec.char_indices() {
        match c {
            '[' => depth += 1,
            ']' => {
                if depth == 0 {
                    bail!("unmatched ']' in '{spec}'");
                }
                depth -= 1;
            }
            ':' if depth == 0 => {
                parts.push(&spec[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    if depth != 0 {
        bail!("unmatched '[' in '{spec}'");
    }
    parts.push(&spec[start..]);
    Ok(parts)
}

fn unbracket(s: &str) -> Result<&str> {
    if let Some(rest) = s.strip_prefix('[') {
        rest.strip_suffix(']')
            .ok_or_else(|| anyhow::anyhow!("malformed bracketed address '{s}'"))
    } else if s.contains('[') || s.contains(']') {
        bail!("malformed bracketed address '{s}'");
    } else {
        Ok(s)
    }
}

fn parse_port(s: &str) -> Result<u16> {
    match s.parse::<u16>() {
        Ok(0) | Err(_) => bail!("'{s}' is not a port in 1-65535"),
        Ok(p) => Ok(p),
    }
}

/// True when `bind_host` exposes a listener beyond loopback (`127.0.0.1`, `::1`, `localhost`).
pub(crate) fn is_non_loopback_host(bind_host: &str) -> bool {
    let h = bind_host.trim().trim_matches(['[', ']']);
    !matches!(h, "127.0.0.1" | "::1" | "localhost")
}

/// Return a human-readable network-exposure warning when a tunnel uses `-R` or binds
/// to a non-loopback address (`0.0.0.0`, `::`, `*`, LAN IP, etc.).
pub(crate) fn exposure_warning(
    kind: TunnelKind,
    bind_host: &str,
    bind_port: u16,
    target: Option<(&str, u16)>,
    conn_name: &str,
) -> Option<String> {
    let non_loopback = is_non_loopback_host(bind_host);
    let bind_ep = format_endpoint(bind_host, bind_port);
    match (kind, non_loopback) {
        (TunnelKind::Remote, true) => {
            let local_ep = target
                .map(|(h, p)| format_endpoint(h, p))
                .unwrap_or_else(|| "local target".to_string());
            Some(format!(
                "remote forward (-R) with non-loopback bind {bind_ep} on '{conn_name}' exposes {local_ep} to external network interfaces (when GatewayPorts is enabled on the server)."
            ))
        }
        (TunnelKind::Remote, false) => {
            let local_ep = target
                .map(|(h, p)| format_endpoint(h, p))
                .unwrap_or_else(|| "local target".to_string());
            Some(format!(
                "remote forward (-R) exposes local target {local_ep} on remote host '{conn_name}' ({bind_ep})."
            ))
        }
        (TunnelKind::Local | TunnelKind::Dynamic, true) => Some(format!(
            "binding {kind} tunnel to non-loopback address {bind_ep} exposes this port to other hosts on the network."
        )),
        (TunnelKind::Local | TunnelKind::Dynamic, false) => None,
    }
}

/// Print a styled warning on stderr whenever a tunnel exposes non-loopback or remote ports.
pub(crate) fn print_exposure_warning(
    kind: TunnelKind,
    bind_host: &str,
    bind_port: u16,
    target: Option<(&str, u16)>,
    conn_name: &str,
) {
    if let Some(msg) = exposure_warning(kind, bind_host, bind_port, target, conn_name) {
        let style = Style::stderr();
        eprintln!(
            "{} {} {}",
            style.mark(Glyph::Ask),
            style.paint(Tone::Warn, "Warning:"),
            style.paint(Tone::Warn, &msg),
        );
    }
}

/// Format an IPv6 literal with brackets for OpenSSH `-L`/`-R`/`-D` specs and display.
pub(crate) fn format_ssh_host(host: &str) -> String {
    if host.contains(':') && !(host.starts_with('[') && host.ends_with(']')) {
        format!("[{host}]")
    } else {
        host.to_string()
    }
}

/// Format `host:port`, bracketing bare IPv6 literals (e.g. `[::1]:8080`).
pub(crate) fn format_endpoint(host: &str, port: u16) -> String {
    format!("{}:{port}", format_ssh_host(host))
}

/// Build the argv for a remote port-forward session (`ssh -N -o ExitOnForwardFailure=yes -R ...`).
pub(crate) fn build_remote_forward_argv(
    conn: &Connection,
    remote_bind_host: &str,
    remote_bind_port: u16,
    local_host: &str,
    local_port: u16,
    shkc: &str,
    allow_password: bool,
) -> Vec<String> {
    let mut argv: Vec<String> = vec!["ssh".into()];
    if conn.use_kerberos {
        argv.push("-K".into());
    }
    if let Some(key) = &conn.key_path {
        argv.push("-i".into());
        argv.push(key.clone());
    }
    argv.push("-o".into());
    argv.push(format!(
        "StrictHostKeyChecking={}",
        ssh_strict_host_key_value(shkc)
    ));
    argv.push("-o".into());
    argv.push("ExitOnForwardFailure=yes".into());
    if allow_password {
        argv.push("-o".into());
        argv.push("NumberOfPasswordPrompts=1".into());
    }
    if let Some(bastion) = &conn.bastion {
        if CloudTransport::parse(bastion).is_some() {
            argv.push("-o".into());
            argv.push(format!(
                "ProxyCommand={}",
                jump_proxy_command(conn, "", shkc, &HopOptions::default())
            ));
        } else if conn.use_kerberos {
            let hop_leading = if allow_password {
                " -K -T -o NumberOfPasswordPrompts=1"
            } else {
                " -K -T"
            };
            argv.push("-o".into());
            argv.push(format!(
                "ProxyCommand={}",
                jump_proxy_command(conn, hop_leading, shkc, &HopOptions::default())
            ));
        } else {
            let bu = conn.bastion_user.as_deref().unwrap_or(&conn.user);
            argv.push("-J".into());
            argv.push(format!("{bu}@{bastion}"));
        }
    }
    argv.push("-p".into());
    argv.push(conn.port.to_string());
    argv.push("-R".into());
    argv.push(format!(
        "{}:{remote_bind_port}:{}:{local_port}",
        format_ssh_host(remote_bind_host),
        format_ssh_host(local_host),
    ));
    argv.push("-N".into());
    argv.push("--".into());
    argv.push(format!("{}@{}", conn.user, conn.host));
    argv
}

/// Spawn a remote port forward (`ssh -N -o ExitOnForwardFailure=yes -R ...`) and
/// return a [`ForwardHandle`] that kills and reaps the child on cancel.
pub(crate) async fn spawn_remote_forward(
    conn: &Connection,
    remote_bind_host: &str,
    remote_bind_port: u16,
    local_host: &str,
    local_port: u16,
    config: &AppConfig,
) -> Result<ForwardHandle> {
    let extra_env =
        crate::services::credentials::askpass_env(config, conn, std::io::stdin().is_terminal())?;
    let argv = build_remote_forward_argv(
        conn,
        remote_bind_host,
        remote_bind_port,
        local_host,
        local_port,
        &config.transport.strict_host_key_checking,
        !extra_env.is_empty(),
    );
    let (cmd_name, args) = argv
        .split_first()
        .ok_or_else(|| anyhow::anyhow!("empty ssh argv"))?;

    let mut cmd = TokioCommand::new(cmd_name);
    if let Some(sock) = config.auth.agent_socket.as_deref() {
        cmd.env(SSH_AUTH_SOCK, sock);
    }
    for (key, value) in extra_env {
        cmd.env(key, value);
    }
    let mut child = cmd
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .context("failed to spawn ssh for remote forward")?;

    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        tokio::select! {
            _ = cancel_rx => {
                let _ = child.kill().await;
                let _ = child.wait().await;
            }
            _ = child.wait() => {}
        }
    });

    Ok(ForwardHandle::new(task, cancel_tx))
}

#[cfg(test)]
mod tests;
