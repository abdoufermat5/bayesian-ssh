//! Ephemeral loopback-only local port forwards for `open_tunnel` / `close_tunnel`.
//!
//! All AI tunnels are strictly local forwards (`-L`) bound to `127.0.0.1` on an
//! OS-assigned ephemeral port (`127.0.0.1:0`). Remote forwards (`-R`) and non-loopback
//! binds (`0.0.0.0`, `::`) are never exposed.

use crate::config::AppConfig;
use crate::models::Connection;
use crate::services::transport::{
    RusshTransport, SshTransport, SubprocessTransport, TransportKind, pick_kind,
};
use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use tokio::net::TcpListener;
use tokio::sync::oneshot;

/// Hardcoded loopback bind address for every AI-opened tunnel.
pub const LOOPBACK_BIND: &str = "127.0.0.1";

/// Hard upper bound on simultaneously active tunnels per AI run.
pub const MAX_ACTIVE_TUNNELS: usize = 4;

/// A live ephemeral loopback tunnel tracked by `RunContext`.
///
/// Dropping or calling [`ActiveTunnel::close`] immediately signals the underlying
/// `ForwardHandle` (or fake test handle) to cancel and tear down.
pub struct ActiveTunnel {
    pub tunnel_id: String,
    pub host: String,
    pub bind_host: String,
    pub local_port: u16,
    pub remote_host: String,
    pub remote_port: u16,
    pub created_at: String,
    cancel_tx: Option<oneshot::Sender<()>>,
}

impl ActiveTunnel {
    pub fn new(
        tunnel_id: String,
        host: String,
        local_port: u16,
        remote_host: String,
        remote_port: u16,
        created_at: String,
        cancel_tx: oneshot::Sender<()>,
    ) -> Self {
        Self {
            tunnel_id,
            host,
            bind_host: LOOPBACK_BIND.to_string(),
            local_port,
            remote_host,
            remote_port,
            created_at,
            cancel_tx: Some(cancel_tx),
        }
    }

    /// Signal the tunnel to shut down immediately. Idempotent.
    pub fn close(&mut self) {
        if let Some(tx) = self.cancel_tx.take() {
            let _ = tx.send(());
        }
    }
}

impl Drop for ActiveTunnel {
    fn drop(&mut self) {
        self.close();
    }
}

/// Opened loopback tunnel handle returned by [`TunnelOpener::open_local`].
pub struct OpenedTunnel {
    pub local_port: u16,
    pub cancel_tx: oneshot::Sender<()>,
}

/// Injectable tunnel opener so tests can verify loopback binding, caps, and teardown
/// without opening real SSH connections.
#[async_trait]
pub trait TunnelOpener: Send + Sync {
    /// Open a local forward bound strictly to `127.0.0.1` on an OS-assigned ephemeral port,
    /// forwarding to `remote_host:remote_port` through `conn`.
    async fn open_local(
        &self,
        conn: &Connection,
        remote_host: &str,
        remote_port: u16,
    ) -> Result<OpenedTunnel>;
}

/// Real tunnel opener delegating to `RusshTransport` / `SubprocessTransport::forward_local`.
pub struct TransportTunnelOpener {
    config: AppConfig,
    native: RusshTransport,
    subprocess: SubprocessTransport,
}

impl TransportTunnelOpener {
    pub fn new(config: &AppConfig) -> Self {
        Self {
            config: config.clone(),
            native: RusshTransport::new(config.clone()),
            subprocess: SubprocessTransport::new(config.clone()),
        }
    }

    async fn pick_ephemeral_loopback_port() -> Result<u16> {
        let listener = TcpListener::bind((LOOPBACK_BIND, 0))
            .await
            .context("bind ephemeral loopback port 127.0.0.1:0")?;
        let port = listener
            .local_addr()
            .context("read bound loopback address")?
            .port();
        drop(listener);
        if port == 0 {
            bail!("OS assigned port 0 on 127.0.0.1");
        }
        Ok(port)
    }
}

#[async_trait]
impl TunnelOpener for TransportTunnelOpener {
    async fn open_local(
        &self,
        conn: &Connection,
        remote_host: &str,
        remote_port: u16,
    ) -> Result<OpenedTunnel> {
        crate::services::pending::ensure_cleared(conn)?;
        let via_subprocess = matches!(pick_kind(conn, &self.config), TransportKind::Subprocess);
        let mut last_err = None;
        for _ in 0..3 {
            let port = Self::pick_ephemeral_loopback_port().await?;
            let res = if via_subprocess {
                self.subprocess
                    .forward_local(conn, LOOPBACK_BIND, port, remote_host, remote_port)
                    .await
            } else {
                self.native
                    .forward_local(conn, LOOPBACK_BIND, port, remote_host, remote_port)
                    .await
            };
            match res {
                Ok(handle) => {
                    let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
                    tokio::spawn(async move {
                        let _ = cancel_rx.await;
                        handle.cancel().await;
                    });
                    return Ok(OpenedTunnel {
                        local_port: port,
                        cancel_tx,
                    });
                }
                Err(e) => {
                    let msg = e.to_string();
                    let retryable_bind =
                        msg.contains("Address already in use") || msg.contains("EADDRINUSE");
                    last_err = Some(anyhow!("forward_local on {LOOPBACK_BIND}:{port}: {e}"));
                    if !retryable_bind {
                        break;
                    }
                }
            }
        }
        Err(last_err.unwrap_or_else(|| anyhow!("failed to open local tunnel")))
    }
}
