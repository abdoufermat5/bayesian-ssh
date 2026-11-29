use std::sync::Arc;
use std::sync::atomic::AtomicU32;

use anyhow::{Result, anyhow};
use tracing::warn;

use super::RusshTransport;
use super::handler::{ActiveConnGuard, ClientHandler};
use crate::models::Connection;
use crate::services::transport::types::{ForwardHandle, TransportError};

impl RusshTransport {
    pub(super) async fn forward_local_impl(
        &self,
        conn: &Connection,
        bind_host: &str,
        bind_port: u16,
        remote_host: &str,
        remote_port: u16,
    ) -> Result<ForwardHandle, TransportError> {
        use tokio::net::TcpListener;

        let (disconnect_tx, mut disconnect_rx) = tokio::sync::oneshot::channel::<String>();
        let handler = ClientHandler::new(self.config.clone(), conn.host.clone(), conn.port)
            .with_disconnect_tx(disconnect_tx);
        let mut handle = self.connect_with_handler(conn, handler, None).await?;
        self.authenticate(&mut handle, conn).await.and_then(|ok| {
            if ok {
                Ok(())
            } else {
                Err(TransportError::Permanent(anyhow!("Authentication failed")))
            }
        })?;

        let listener = TcpListener::bind((bind_host, bind_port))
            .await
            .map_err(|e| TransportError::Permanent(anyhow!("bind {bind_host}:{bind_port}: {e}")))?;

        // `Handle::channel_open_direct_tcpip` takes `&self`, so share via `Arc`
        // without a mutex to allow concurrent channel opens across RTTs.
        let ssh = Arc::new(handle);
        let active_conns = Arc::new(AtomicU32::new(0));
        let active_for_loop = Arc::clone(&active_conns);
        let remote_host = remote_host.to_string();
        let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel::<()>();
        let (exit_tx, exit_rx) = tokio::sync::oneshot::channel::<Result<(), TransportError>>();

        let task = tokio::spawn(async move {
            let outcome = loop {
                tokio::select! {
                    biased;
                    _ = &mut cancel_rx => break Ok(()),
                    reason = &mut disconnect_rx => {
                        let msg = reason.unwrap_or_else(|_| "SSH session closed".to_string());
                        break Err(TransportError::Permanent(anyhow!(
                            "local forward disconnected: {msg}"
                        )));
                    }
                    result = listener.accept() => {
                        let (stream, peer_addr) = match result {
                            Ok(pair) => pair,
                            Err(e) => {
                                break Err(TransportError::Permanent(anyhow!(
                                    "local forward accept failed: {e}"
                                )));
                            }
                        };
                        let _ = stream.set_nodelay(true);
                        let ssh2 = Arc::clone(&ssh);
                        let rhost = remote_host.clone();
                        let counter = Arc::clone(&active_for_loop);
                        tokio::spawn(async move {
                            let channel = ssh2
                                .channel_open_direct_tcpip(
                                    rhost,
                                    remote_port as u32,
                                    peer_addr.ip().to_string(),
                                    peer_addr.port() as u32,
                                )
                                .await;
                            match channel {
                                Ok(chan) => {
                                    let _guard = ActiveConnGuard::enter(counter);
                                    proxy_tcp_channel(stream, chan).await;
                                }
                                Err(e) => warn!("direct-tcpip open failed: {e}"),
                            }
                        });
                    }
                }
            };
            let _ = ssh
                .disconnect(russh::Disconnect::ByApplication, "", "en")
                .await;
            let _ = exit_tx.send(outcome);
        });

        Ok(ForwardHandle::with_exit(task, cancel_tx, exit_rx).with_active_conns(active_conns))
    }

    pub(super) async fn forward_remote_impl(
        &self,
        conn: &Connection,
        remote_bind_host: &str,
        remote_bind_port: u16,
        local_host: &str,
        local_port: u16,
    ) -> Result<ForwardHandle, TransportError> {
        let active_conns = Arc::new(AtomicU32::new(0));
        let (disconnect_tx, disconnect_rx) = tokio::sync::oneshot::channel::<String>();
        let handler = ClientHandler::new(self.config.clone(), conn.host.clone(), conn.port)
            .with_remote_forward(
                local_host.to_string(),
                local_port,
                Arc::clone(&active_conns),
            )
            .with_disconnect_tx(disconnect_tx);

        let mut handle = self.connect_with_handler(conn, handler, None).await?;
        self.authenticate(&mut handle, conn).await.and_then(|ok| {
            if ok {
                Ok(())
            } else {
                Err(TransportError::Permanent(anyhow!("Authentication failed")))
            }
        })?;

        let bind_addr = remote_bind_host.trim().trim_matches(['[', ']']).to_string();
        let bound_port = handle
            .tcpip_forward(bind_addr.clone(), u32::from(remote_bind_port))
            .await
            .map_err(|e| match e {
                russh::Error::RequestDenied => TransportError::Permanent(anyhow!(
                    "remote port forwarding failed for {bind_addr}:{remote_bind_port} (request denied)"
                )),
                other => TransportError::Permanent(anyhow!(
                    "remote port forwarding failed for {bind_addr}:{remote_bind_port}: {other}"
                )),
            })?;
        let cancel_port = if remote_bind_port == 0 && bound_port > 0 {
            bound_port
        } else {
            u32::from(remote_bind_port)
        };

        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
        let (exit_tx, exit_rx) = tokio::sync::oneshot::channel::<Result<(), TransportError>>();

        let task = tokio::spawn(async move {
            let outcome = tokio::select! {
                biased;
                _ = cancel_rx => {
                    let _ = handle.cancel_tcpip_forward(bind_addr, cancel_port).await;
                    let _ = handle
                        .disconnect(russh::Disconnect::ByApplication, "", "en")
                        .await;
                    Ok(())
                }
                reason = disconnect_rx => {
                    let msg = reason.unwrap_or_else(|_| "SSH session closed".to_string());
                    Err(TransportError::Permanent(anyhow!(
                        "remote forward disconnected: {msg}"
                    )))
                }
            };
            let _ = exit_tx.send(outcome);
        });

        Ok(ForwardHandle::with_exit(task, cancel_tx, exit_rx).with_active_conns(active_conns))
    }

    pub(super) async fn forward_dynamic_impl(
        &self,
        conn: &Connection,
        bind_host: &str,
        bind_port: u16,
    ) -> Result<ForwardHandle, TransportError> {
        use tokio::net::TcpListener;

        let (disconnect_tx, mut disconnect_rx) = tokio::sync::oneshot::channel::<String>();
        let handler = ClientHandler::new(self.config.clone(), conn.host.clone(), conn.port)
            .with_disconnect_tx(disconnect_tx);
        let mut handle = self.connect_with_handler(conn, handler, None).await?;
        self.authenticate(&mut handle, conn).await.and_then(|ok| {
            if ok {
                Ok(())
            } else {
                Err(TransportError::Permanent(anyhow!("Authentication failed")))
            }
        })?;

        let listener = TcpListener::bind((bind_host, bind_port))
            .await
            .map_err(|e| TransportError::Permanent(anyhow!("bind {bind_host}:{bind_port}: {e}")))?;

        let ssh = Arc::new(handle);
        let active_conns = Arc::new(AtomicU32::new(0));
        let active_for_loop = Arc::clone(&active_conns);
        let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel::<()>();
        let (exit_tx, exit_rx) = tokio::sync::oneshot::channel::<Result<(), TransportError>>();

        let task = tokio::spawn(async move {
            let outcome = loop {
                tokio::select! {
                    biased;
                    _ = &mut cancel_rx => break Ok(()),
                    reason = &mut disconnect_rx => {
                        let msg = reason.unwrap_or_else(|_| "SSH session closed".to_string());
                        break Err(TransportError::Permanent(anyhow!(
                            "dynamic proxy disconnected: {msg}"
                        )));
                    }
                    result = listener.accept() => {
                        let (stream, peer_addr) = match result {
                            Ok(pair) => pair,
                            Err(e) => {
                                break Err(TransportError::Permanent(anyhow!(
                                    "dynamic proxy accept failed: {e}"
                                )));
                            }
                        };
                        let _ = stream.set_nodelay(true);
                        let ssh2 = Arc::clone(&ssh);
                        let counter = Arc::clone(&active_for_loop);
                        tokio::spawn(async move {
                            use crate::services::transport::socks5;
                            let mut stream = stream;
                            match socks5::handshake(&mut stream).await {
                                Ok((target_host, target_port)) => {
                                    let channel = ssh2
                                        .channel_open_direct_tcpip(
                                            target_host,
                                            target_port as u32,
                                            peer_addr.ip().to_string(),
                                            peer_addr.port() as u32,
                                        )
                                        .await;
                                    match channel {
                                        Ok(chan) => {
                                            if socks5::send_reply(&mut stream, socks5::REP_SUCCEEDED).await.is_ok() {
                                                let _guard = ActiveConnGuard::enter(counter);
                                                proxy_tcp_channel(stream, chan).await;
                                            }
                                        }
                                        Err(e) => {
                                            let _ = socks5::send_reply(&mut stream, socks5::REP_HOST_UNREACHABLE).await;
                                            warn!("dynamic proxy: direct-tcpip failed: {e}");
                                        }
                                    }
                                }
                                Err(e) => warn!("dynamic proxy: SOCKS5 handshake failed: {e}"),
                            }
                        });
                    }
                }
            };
            let _ = ssh
                .disconnect(russh::Disconnect::ByApplication, "", "en")
                .await;
            let _ = exit_tx.send(outcome);
        });

        Ok(ForwardHandle::with_exit(task, cancel_tx, exit_rx).with_active_conns(active_conns))
    }
}

const TUNNEL_COPY_BUF_SIZE: usize = 64 * 1024;

/// Bidirectionally proxy bytes between a local `TcpStream` and an SSH `direct-tcpip` channel.
pub(super) async fn proxy_tcp_channel(
    stream: tokio::net::TcpStream,
    channel: russh::Channel<russh::client::Msg>,
) {
    use tokio::io::copy_bidirectional_with_sizes;
    let mut tcp = stream;
    let mut ssh = channel.into_stream();
    let _ = copy_bidirectional_with_sizes(
        &mut tcp,
        &mut ssh,
        TUNNEL_COPY_BUF_SIZE,
        TUNNEL_COPY_BUF_SIZE,
    )
    .await;
}
