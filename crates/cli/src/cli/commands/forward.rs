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

    eprintln!(
        "→  Forwarding {} → {} via {} ({})",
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
    eprintln!("\nShutting down tunnel…");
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

    eprintln!(
        "→  Remote forwarding {}:{} → {} via {} (subprocess)",
        connection.name,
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
    eprintln!("\nShutting down tunnel…");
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
    if let Some(bastion) = &conn.bastion {
        if CloudTransport::parse(bastion).is_some() {
            argv.push("-o".into());
            argv.push(format!(
                "ProxyCommand={}",
                jump_proxy_command(conn, "", shkc, &HopOptions::default())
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
    let argv = build_remote_forward_argv(
        conn,
        remote_bind_host,
        remote_bind_port,
        local_host,
        local_port,
        &config.transport.strict_host_key_checking,
    );
    let (cmd_name, args) = argv
        .split_first()
        .ok_or_else(|| anyhow::anyhow!("empty ssh argv"))?;

    let mut cmd = TokioCommand::new(cmd_name);
    if let Some(sock) = config.auth.agent_socket.as_deref() {
        cmd.env(SSH_AUTH_SOCK, sock);
    }
    if let Ok(extra_env) =
        crate::services::credentials::askpass_env(config, conn, std::io::stdin().is_terminal())
    {
        for (key, value) in extra_env {
            cmd.env(key, value);
        }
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
mod tests {
    use super::*;

    #[test]
    fn local_three_part_defaults_loopback() {
        let (bh, bp, rh, rp) = parse_local_spec("8080:db.internal:5432").unwrap();
        assert_eq!(bh, "127.0.0.1");
        assert_eq!(bp, 8080);
        assert_eq!(rh, "db.internal");
        assert_eq!(rp, 5432);
    }

    #[test]
    fn local_four_part_custom_bind() {
        let (bh, bp, rh, rp) = parse_local_spec("0.0.0.0:3306:mysql.lan:3306").unwrap();
        assert_eq!(bh, "0.0.0.0");
        assert_eq!(bp, 3306);
        assert_eq!(rh, "mysql.lan");
        assert_eq!(rp, 3306);
    }

    #[test]
    fn local_invalid_spec_errors() {
        assert!(parse_local_spec("8080").is_err());
        assert!(parse_local_spec("bad:port:host:80").is_err());
        assert!(parse_local_spec("8080::80").is_err());
        assert!(parse_local_spec(":8080:host:80").is_err());
        assert!(parse_local_spec("0:host:80").is_err());
        assert!(parse_local_spec("8080:host:0").is_err());
        assert!(parse_local_spec("a:1:host:2:3").is_err());
        assert!(parse_local_spec("[::1:8080:host:80").is_err());
        assert!(parse_local_spec("::1]:8080:host:80").is_err());
    }

    #[test]
    fn local_bracketed_ipv6() {
        let (bh, bp, rh, rp) = parse_local_spec("[::1]:8080:[fe80::1]:80").unwrap();
        assert_eq!(bh, "::1");
        assert_eq!(bp, 8080);
        assert_eq!(rh, "fe80::1");
        assert_eq!(rp, 80);

        let (bh, bp, rh, rp) = parse_local_spec("5432:[::1]:5432").unwrap();
        assert_eq!(bh, "127.0.0.1");
        assert_eq!(bp, 5432);
        assert_eq!(rh, "::1");
        assert_eq!(rp, 5432);
    }

    #[test]
    fn remote_spec_parsing() {
        let (rb, rp, lh, lp) = parse_remote_spec("8080:127.0.0.1:3000").unwrap();
        assert_eq!(rb, "127.0.0.1");
        assert_eq!(rp, 8080);
        assert_eq!(lh, "127.0.0.1");
        assert_eq!(lp, 3000);

        let (rb, rp, lh, lp) = parse_remote_spec("0.0.0.0:9000:localhost:4000").unwrap();
        assert_eq!(rb, "0.0.0.0");
        assert_eq!(rp, 9000);
        assert_eq!(lh, "localhost");
        assert_eq!(lp, 4000);

        let (rb, rp, lh, lp) = parse_remote_spec("[::]:8443:[::1]:443").unwrap();
        assert_eq!(rb, "::");
        assert_eq!(rp, 8443);
        assert_eq!(lh, "::1");
        assert_eq!(lp, 443);

        assert!(parse_remote_spec("8080").is_err());
        assert!(parse_remote_spec("0:127.0.0.1:3000").is_err());
        assert!(parse_remote_spec("8080::3000").is_err());
    }

    #[test]
    fn dynamic_spec_parsing() {
        let (bh, bp) = parse_dynamic_spec("1080").unwrap();
        assert_eq!(bh, "127.0.0.1");
        assert_eq!(bp, 1080);

        let (bh, bp) = parse_dynamic_spec("0.0.0.0:1080").unwrap();
        assert_eq!(bh, "0.0.0.0");
        assert_eq!(bp, 1080);

        let (bh, bp) = parse_dynamic_spec("[::1]:9050").unwrap();
        assert_eq!(bh, "::1");
        assert_eq!(bp, 9050);

        let (bh, bp) = parse_dynamic_spec("[::]:9050").unwrap();
        assert_eq!(bh, "::");
        assert_eq!(bp, 9050);

        assert!(parse_dynamic_spec("").is_err());
        assert!(parse_dynamic_spec("0").is_err());
        assert!(parse_dynamic_spec(":1080").is_err());
        assert!(parse_dynamic_spec("127.0.0.1:1080:2080").is_err());
        assert!(parse_dynamic_spec("[::1:1080").is_err());
        assert!(parse_dynamic_spec("127.0.0.1:notaport").is_err());
    }

    #[test]
    fn non_loopback_and_exposure_warnings() {
        assert!(!is_non_loopback_host("127.0.0.1"));
        assert!(!is_non_loopback_host("::1"));
        assert!(!is_non_loopback_host("[::1]"));
        assert!(!is_non_loopback_host("localhost"));
        assert!(is_non_loopback_host("0.0.0.0"));
        assert!(is_non_loopback_host("::"));
        assert!(is_non_loopback_host("[::]"));
        assert!(is_non_loopback_host("*"));
        assert!(is_non_loopback_host("192.168.1.5"));

        // Loopback -L and -D emit no warning.
        assert!(
            exposure_warning(
                TunnelKind::Local,
                "127.0.0.1",
                5432,
                Some(("localhost", 5432)),
                "db01"
            )
            .is_none()
        );
        assert!(
            exposure_warning(TunnelKind::Local, "::1", 5432, Some(("::1", 5432)), "db01").is_none()
        );
        assert!(
            exposure_warning(TunnelKind::Dynamic, "localhost", 1080, None, "bastion").is_none()
        );

        // Non-loopback -L and -D emit warnings.
        let local_warn = exposure_warning(
            TunnelKind::Local,
            "0.0.0.0",
            5432,
            Some(("db.internal", 5432)),
            "db01",
        )
        .expect("non-loopback -L should warn");
        assert!(local_warn.contains("non-loopback"));
        assert!(local_warn.contains("0.0.0.0:5432"));

        let dyn_warn = exposure_warning(TunnelKind::Dynamic, "::", 1080, None, "bastion")
            .expect("non-loopback -D should warn");
        assert!(dyn_warn.contains("[::]:1080"));

        // -R ALWAYS warns, even on loopback, and flags GatewayPorts when non-loopback.
        let remote_loopback = exposure_warning(
            TunnelKind::Remote,
            "127.0.0.1",
            8080,
            Some(("127.0.0.1", 3000)),
            "app01",
        )
        .expect("loopback -R should warn");
        assert!(remote_loopback.contains("-R"));
        assert!(remote_loopback.contains("app01"));

        let remote_exposed = exposure_warning(
            TunnelKind::Remote,
            "0.0.0.0",
            8080,
            Some(("127.0.0.1", 3000)),
            "app01",
        )
        .expect("non-loopback -R should warn");
        assert!(remote_exposed.contains("non-loopback"));
        assert!(remote_exposed.contains("GatewayPorts"));
    }

    #[test]
    fn remote_forward_argv_direct_and_options() {
        let mut conn = Connection::new("app01".into(), "10.0.1.5".into(), "deploy".into(), 2222);
        conn.use_kerberos = true;
        conn.key_path = Some("/home/user/.ssh/id_ed25519".into());

        let argv = build_remote_forward_argv(&conn, "::1", 8080, "::1", 3000, "strict");
        assert_eq!(argv[0], "ssh");
        assert!(argv.contains(&"-K".to_string()));
        assert!(
            argv.windows(2)
                .any(|w| w == ["-i", "/home/user/.ssh/id_ed25519"])
        );
        assert!(
            argv.windows(2)
                .any(|w| w == ["-o", "StrictHostKeyChecking=yes"])
        );
        assert!(
            argv.windows(2)
                .any(|w| w == ["-o", "ExitOnForwardFailure=yes"])
        );
        assert!(argv.windows(2).any(|w| w == ["-p", "2222"]));
        assert!(
            argv.windows(2)
                .any(|w| w == ["-R", "[::1]:8080:[::1]:3000"])
        );
        assert!(argv.contains(&"-N".to_string()));
        assert_eq!(&argv[argv.len() - 2..], &["--", "deploy@10.0.1.5"]);
    }

    #[test]
    fn remote_forward_argv_supports_jump_and_cloud_bastion() {
        let mut jump_conn = Connection::new("app01".into(), "10.0.1.5".into(), "deploy".into(), 22);
        jump_conn.bastion = Some("jump.example.com".into());
        jump_conn.bastion_user = Some("ops".into());

        let argv = build_remote_forward_argv(
            &jump_conn,
            "127.0.0.1",
            8080,
            "127.0.0.1",
            3000,
            "accept-new",
        );
        assert!(argv.windows(2).any(|w| w == ["-J", "ops@jump.example.com"]));
        assert!(
            argv.windows(2)
                .any(|w| w == ["-o", "StrictHostKeyChecking=accept-new"])
        );

        let mut ssm_conn = Connection::new(
            "ec2".into(),
            "i-0123456789abcdef0".into(),
            "ec2-user".into(),
            22,
        );
        ssm_conn.bastion = Some("ssm://eu-west-1".into());
        let argv =
            build_remote_forward_argv(&ssm_conn, "127.0.0.1", 8080, "127.0.0.1", 3000, "strict");
        assert!(!argv.contains(&"-J".to_string()));
        assert!(
            argv.iter()
                .any(|a| a.starts_with("ProxyCommand=") && a.contains("aws ssm"))
        );
    }
}
