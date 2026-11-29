//! Native SSH transport powered by `russh`.
//!
//! Implements `SshTransport` using the pure-Rust `russh` crate.
//! Eligible connections (no kerberos, no bastion) use this path by default.

mod auth;
mod exec;
mod forward;
mod handler;
mod shell;
#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow};
use async_trait::async_trait;
use russh::client::{self, Handle};

use crate::config::AppConfig;
use crate::models::Connection;
use crate::services::recording::SharedRecorder;
use crate::services::transport::types::{
    ExecOptions, ExecOutput, ForwardHandle, LimitedOutput, PtyIo, SftpSession, ShellHandle,
    SshTransport, TransportError,
};
use handler::ClientHandler;

/// Tuned `russh` client configuration.
///
/// - `nodelay`: disables Nagle's algorithm to avoid 40–200ms delayed-ACK stalls
///   on interactive shells, tunnels, and SFTP RPCs.
/// - `window_size`: 8 MiB flow-control window for high-BDP links.
/// - `keepalive_interval` / `keepalive_max`: detect dead peers after ~90s.
pub(super) fn build_client_config() -> client::Config {
    client::Config {
        nodelay: true,
        window_size: 8 * 1024 * 1024,
        keepalive_interval: Some(Duration::from_secs(30)),
        keepalive_max: 3,
        ..client::Config::default()
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// RusshTransport
// ──────────────────────────────────────────────────────────────────────────────

pub struct RusshTransport {
    config: AppConfig,
}

impl RusshTransport {
    pub fn new(config: AppConfig) -> Self {
        Self { config }
    }

    async fn connect(&self, conn: &Connection) -> Result<Handle<ClientHandler>, TransportError> {
        self.connect_with(conn, false, None).await
    }

    async fn connect_with(
        &self,
        conn: &Connection,
        quiet: bool,
        connect_timeout: Option<Duration>,
    ) -> Result<Handle<ClientHandler>, TransportError> {
        let handler =
            ClientHandler::new(self.config.clone(), conn.host.clone(), conn.port).quiet(quiet);
        self.connect_with_handler(conn, handler, connect_timeout)
            .await
    }

    async fn connect_with_handler(
        &self,
        conn: &Connection,
        handler: ClientHandler,
        connect_timeout: Option<Duration>,
    ) -> Result<Handle<ClientHandler>, TransportError> {
        let russh_config = Arc::new(build_client_config());
        let connect = client::connect(russh_config, (conn.host.as_str(), conn.port), handler);
        let res = match connect_timeout {
            Some(t) => tokio::time::timeout(t, connect).await.map_err(|_| {
                TransportError::Permanent(anyhow!(
                    "connect to {}:{} timed out after {}s",
                    conn.host,
                    conn.port,
                    t.as_secs()
                ))
            })?,
            None => connect.await,
        };
        res.map_err(|e| TransportError::Permanent(anyhow!("TCP/SSH connect failed: {e}")))
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// SshTransport impl
// ──────────────────────────────────────────────────────────────────────────────

#[async_trait]
impl SshTransport for RusshTransport {
    /// Open an interactive shell, bridging PtyIo channels to the SSH channel.
    async fn open_shell(
        &self,
        conn: &Connection,
        io: PtyIo,
    ) -> Result<ShellHandle, TransportError> {
        self.open_shell_impl(conn, io).await
    }

    async fn exec(&self, conn: &Connection, command: &str) -> Result<ExecOutput, TransportError> {
        self.run_exec(conn, command).await
    }

    async fn exec_limited(
        &self,
        conn: &Connection,
        command: &str,
        opts: &ExecOptions,
    ) -> Result<LimitedOutput, TransportError> {
        self.run_exec_limited(conn, command, opts).await
    }

    async fn open_sftp(&self, conn: &Connection) -> Result<Box<dyn SftpSession>, TransportError> {
        self.open_sftp_after(conn, false, None).await
    }

    /// [`SshTransport::open_sftp_limited`]: no password prompt (an MCP server has no TTY
    /// the user can answer), and the connect/authentication phase is bounded.
    async fn open_sftp_limited(
        &self,
        conn: &Connection,
        opts: &ExecOptions,
    ) -> Result<Box<dyn SftpSession>, TransportError> {
        self.open_sftp_after(conn, opts.non_interactive, opts.connect_timeout)
            .await
    }

    fn name(&self) -> &'static str {
        "native-russh"
    }

    async fn forward_local(
        &self,
        conn: &Connection,
        bind_host: &str,
        bind_port: u16,
        remote_host: &str,
        remote_port: u16,
    ) -> Result<ForwardHandle, TransportError> {
        self.forward_local_impl(conn, bind_host, bind_port, remote_host, remote_port)
            .await
    }

    async fn forward_remote(
        &self,
        conn: &Connection,
        remote_bind_host: &str,
        remote_bind_port: u16,
        local_host: &str,
        local_port: u16,
    ) -> Result<ForwardHandle, TransportError> {
        self.forward_remote_impl(
            conn,
            remote_bind_host,
            remote_bind_port,
            local_host,
            local_port,
        )
        .await
    }

    async fn forward_dynamic(
        &self,
        conn: &Connection,
        bind_host: &str,
        bind_port: u16,
    ) -> Result<ForwardHandle, TransportError> {
        self.forward_dynamic_impl(conn, bind_host, bind_port).await
    }

    async fn run_interactive(
        &self,
        conn: &Connection,
        recorder: Option<SharedRecorder>,
    ) -> Result<i32, TransportError> {
        self.run_interactive_impl(conn, recorder).await
    }
}

#[cfg(test)]
mod config_tests {
    use super::*;

    #[test]
    fn client_config_enables_nodelay_window_and_keepalive() {
        let cfg = build_client_config();
        assert!(cfg.nodelay);
        assert_eq!(cfg.window_size, 8 * 1024 * 1024);
        assert_eq!(cfg.keepalive_interval, Some(Duration::from_secs(30)));
        assert_eq!(cfg.keepalive_max, 3);
    }
}
