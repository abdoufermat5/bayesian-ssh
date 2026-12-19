//! Forwarding argv helpers: IPv6 brackets, `-R` specs, and bastion hops.

use crate::models::Connection;

use super::{HopOptions, jump_proxy_command};

/// Bracket raw IPv6 addresses for OpenSSH `-L`/`-R`/`-D` specs without double-bracketing.
pub(super) fn format_forward_host(host: &str) -> String {
    let trimmed = host.trim();
    if trimmed.contains(':') && !(trimmed.starts_with('[') && trimmed.ends_with(']')) {
        format!("[{trimmed}]")
    } else {
        trimmed.to_string()
    }
}

/// Format an OpenSSH `-R [bind:]remote_port:local_host:local_port` specification.
pub(super) fn format_remote_forward_spec(
    remote_bind_host: &str,
    remote_bind_port: u16,
    local_host: &str,
    local_port: u16,
) -> String {
    let bind = format_forward_host(remote_bind_host);
    let local = format_forward_host(local_host);
    if bind.is_empty() {
        format!("{remote_bind_port}:{local}:{local_port}")
    } else {
        format!("{bind}:{remote_bind_port}:{local}:{local_port}")
    }
}

/// Append jump-host / Kerberos bastion / cloud `ProxyCommand` routing flags for forwarding.
pub(super) fn push_forward_bastion_args(
    argv: &mut Vec<String>,
    conn: &Connection,
    shkc: &str,
    allow_password: bool,
) {
    let Some(bastion) = &conn.bastion else {
        return;
    };
    if let Some(cloud) = crate::services::transport::cloud::CloudTransport::parse(bastion) {
        argv.push("-o".into());
        argv.push(format!(
            "ProxyCommand={}",
            cloud.proxy_command(&conn.host, conn.port)
        ));
    } else if conn.use_kerberos {
        // Propagate `-K` onto the jump hop; OpenSSH `-J` does not forward `-K` flags.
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
