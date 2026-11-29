use std::time::Duration;

use anyhow::Result;
use chrono::Utc;
use tokio::sync::watch;
use tracing::{debug, info, warn};

use super::{SupervisorConfig, TunnelTransport, is_permanent_tunnel_error, validate_tunnel};
use crate::models::{Connection, Tunnel, TunnelKind, TunnelRuntimeState};
use crate::services::transport::{
    ForwardHandle, SshTransport, TransportError, execute_with_fallback,
};

/// Open a single [`ForwardHandle`] for `tunnel` over `transport`.
async fn open_with_transport(
    transport: &dyn SshTransport,
    tunnel: &Tunnel,
    conn: &Connection,
) -> Result<ForwardHandle, TransportError> {
    validate_tunnel(tunnel).map_err(TransportError::permanent)?;
    match tunnel.kind {
        TunnelKind::Local => {
            let remote_host = tunnel.remote_host.as_deref().unwrap_or_default();
            let remote_port = tunnel.remote_port.unwrap_or(0);
            transport
                .forward_local(
                    conn,
                    &tunnel.bind_host,
                    tunnel.bind_port,
                    remote_host,
                    remote_port,
                )
                .await
        }
        TunnelKind::Remote => {
            let local_host = tunnel.remote_host.as_deref().unwrap_or_default();
            let local_port = tunnel.remote_port.unwrap_or(0);
            transport
                .forward_remote(
                    conn,
                    &tunnel.bind_host,
                    tunnel.bind_port,
                    local_host,
                    local_port,
                )
                .await
        }
        TunnelKind::Dynamic => {
            transport
                .forward_dynamic(conn, &tunnel.bind_host, tunnel.bind_port)
                .await
        }
    }
}

async fn open_tunnel_handle(
    source: &TunnelTransport,
    tunnel: &Tunnel,
    conn: &Connection,
) -> Result<ForwardHandle, TransportError> {
    validate_tunnel(tunnel).map_err(TransportError::permanent)?;
    match source {
        TunnelTransport::Auto(cfg) => {
            execute_with_fallback(conn, cfg, |transport| {
                let t = tunnel.clone();
                let c = conn.clone();
                Box::pin(async move { open_with_transport(transport, &t, &c).await })
            })
            .await
        }
        TunnelTransport::Fixed(transport) => {
            open_with_transport(transport.as_ref(), tunnel, conn).await
        }
    }
}

async fn wait_for_stop(stop_rx: &mut watch::Receiver<bool>) {
    if *stop_rx.borrow() {
        return;
    }
    loop {
        if stop_rx.changed().await.is_err() {
            return;
        }
        if *stop_rx.borrow() {
            return;
        }
    }
}

fn set_state(tx: &watch::Sender<TunnelRuntimeState>, next: TunnelRuntimeState) {
    let _ = tx.send(next);
}

pub(super) async fn supervise_loop(
    transport: TunnelTransport,
    config: SupervisorConfig,
    tunnel: Tunnel,
    connection: Connection,
    state_tx: watch::Sender<TunnelRuntimeState>,
    mut stop_rx: watch::Receiver<bool>,
) {
    let mut attempt: u32 = 0;

    loop {
        if *stop_rx.borrow() {
            set_state(&state_tx, TunnelRuntimeState::Stopped);
            return;
        }

        set_state(&state_tx, TunnelRuntimeState::Starting);

        let open_result = tokio::select! {
            biased;
            () = wait_for_stop(&mut stop_rx) => {
                set_state(&state_tx, TunnelRuntimeState::Stopped);
                return;
            }
            res = open_tunnel_handle(&transport, &tunnel, &connection) => res,
        };

        let drop_reason = match open_result {
            Ok(mut handle) => {
                if *stop_rx.borrow() {
                    handle.cancel().await;
                    set_state(&state_tx, TunnelRuntimeState::Stopped);
                    return;
                }

                let since = Utc::now();
                let active_started = tokio::time::Instant::now();
                let mut last_conns = handle.active_conns();
                info!(
                    tunnel = %tunnel.name,
                    kind = %tunnel.kind,
                    host = %connection.host,
                    "tunnel active"
                );
                set_state(
                    &state_tx,
                    TunnelRuntimeState::Active {
                        since,
                        active_conns: last_conns,
                    },
                );

                let poll_interval = config.metrics_poll_interval.max(Duration::from_millis(50));
                let mut metrics_tick = tokio::time::interval(poll_interval);
                metrics_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                metrics_tick.tick().await;

                let reason = loop {
                    tokio::select! {
                        biased;
                        () = wait_for_stop(&mut stop_rx) => {
                            debug!(tunnel = %tunnel.name, "stopping active tunnel");
                            handle.cancel().await;
                            set_state(&state_tx, TunnelRuntimeState::Stopped);
                            return;
                        }
                        exit_res = handle.wait() => {
                            match exit_res {
                                Ok(()) => break "tunnel exited unexpectedly".to_string(),
                                Err(err) => {
                                    let any_err = anyhow::Error::from(err);
                                    let permanent = is_permanent_tunnel_error(&any_err);
                                    let reason = format!("{any_err:#}");
                                    if permanent {
                                        warn!(
                                            tunnel = %tunnel.name,
                                            error = %reason,
                                            "tunnel failed permanently"
                                        );
                                        set_state(
                                            &state_tx,
                                            TunnelRuntimeState::Failed {
                                                reason,
                                                permanent: true,
                                            },
                                        );
                                        return;
                                    }
                                    break reason;
                                }
                            }
                        }
                        _ = metrics_tick.tick() => {
                            let conns = handle.active_conns();
                            if conns != last_conns {
                                last_conns = conns;
                                set_state(
                                    &state_tx,
                                    TunnelRuntimeState::Active {
                                        since,
                                        active_conns: conns,
                                    },
                                );
                            }
                        }
                    }
                };

                if active_started.elapsed() >= config.stable_after {
                    attempt = 0;
                }
                reason
            }
            Err(err) => {
                let any_err = anyhow::Error::from(err);
                let permanent = is_permanent_tunnel_error(&any_err);
                let reason = format!("{any_err:#}");
                if permanent {
                    warn!(
                        tunnel = %tunnel.name,
                        error = %reason,
                        "tunnel open failed permanently"
                    );
                    set_state(
                        &state_tx,
                        TunnelRuntimeState::Failed {
                            reason,
                            permanent: true,
                        },
                    );
                    return;
                }
                reason
            }
        };

        if !tunnel.auto_reconnect {
            warn!(
                tunnel = %tunnel.name,
                error = %drop_reason,
                "tunnel failed (auto_reconnect disabled)"
            );
            set_state(
                &state_tx,
                TunnelRuntimeState::Failed {
                    reason: drop_reason,
                    permanent: false,
                },
            );
            return;
        }

        attempt = attempt.saturating_add(1);
        let delay = config.backoff.delay_for_attempt(attempt);
        let next_retry_ms = u64::try_from(delay.as_millis()).unwrap_or(u64::MAX);
        warn!(
            tunnel = %tunnel.name,
            attempt,
            next_retry_ms,
            error = %drop_reason,
            "tunnel dropped transiently, scheduling reconnect"
        );
        set_state(
            &state_tx,
            TunnelRuntimeState::Reconnecting {
                attempt,
                next_retry_ms,
                last_error: drop_reason,
            },
        );

        tokio::select! {
            biased;
            () = wait_for_stop(&mut stop_rx) => {
                set_state(&state_tx, TunnelRuntimeState::Stopped);
                return;
            }
            () = tokio::time::sleep(delay) => {}
        }
    }
}
