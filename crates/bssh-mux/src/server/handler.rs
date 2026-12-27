//! Per-client protocol framing and command dispatch for `bssh-mux`.

use super::session::{LiveEvent, SessionHandle, decrement_attached, spawn_session};
use crate::protocol::{
    MuxClientMsg, MuxServerMsg, MuxSessionInfo, read_frame, verify_auth_hmac, write_frame,
};
use anyhow::{Context, Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use portable_pty::PtySize;
use std::collections::HashMap;
use std::io::Write;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::UnixStream;
use tokio::sync::{RwLock, broadcast, mpsc};
use tokio::task::JoinHandle;
use tracing::warn;
use uuid::Uuid;

const AUTH_TIMEOUT: Duration = Duration::from_secs(10);
const OUTBOUND_CHANNEL_CAPACITY: usize = 512;

pub(super) async fn handle_connection(
    stream: UnixStream,
    token: Arc<String>,
    sessions: Arc<RwLock<HashMap<Uuid, Arc<SessionHandle>>>>,
    ring_capacity: usize,
) -> Result<()> {
    let (mut reader, mut writer) = stream.into_split();

    // First frame must be a valid HMAC-authenticated Auth message.
    let auth_frame = tokio::time::timeout(AUTH_TIMEOUT, read_frame::<_, MuxClientMsg>(&mut reader))
        .await
        .context("auth handshake timed out")??;

    match auth_frame {
        Some(MuxClientMsg::Auth { token_hmac, nonce })
            if verify_auth_hmac(token.as_bytes(), &nonce, &token_hmac) =>
        {
            write_frame(&mut writer, &MuxServerMsg::AuthOk).await?;
        }
        Some(MuxClientMsg::Auth { .. }) => {
            let _ = write_frame(
                &mut writer,
                &MuxServerMsg::AuthErr {
                    reason: "invalid authentication tag".into(),
                },
            )
            .await;
            bail!("client authentication failed");
        }
        Some(_) => {
            let _ = write_frame(
                &mut writer,
                &MuxServerMsg::AuthErr {
                    reason: "expected auth frame first".into(),
                },
            )
            .await;
            bail!("client sent non-auth message before handshake");
        }
        None => return Ok(()),
    }

    let (out_tx, mut out_rx) = mpsc::channel::<MuxServerMsg>(OUTBOUND_CHANNEL_CAPACITY);
    let writer_task = tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            if write_frame(&mut writer, &msg).await.is_err() {
                break;
            }
        }
    });

    let mut attached: HashMap<Uuid, (Arc<SessionHandle>, JoinHandle<()>)> = HashMap::new();

    while let Some(msg) = read_frame::<_, MuxClientMsg>(&mut reader).await? {
        match msg {
            MuxClientMsg::Auth { .. } => {
                let _ = out_tx
                    .send(MuxServerMsg::Error {
                        message: "already authenticated".into(),
                    })
                    .await;
            }
            MuxClientMsg::Ping => {
                let _ = out_tx.send(MuxServerMsg::Pong).await;
            }
            MuxClientMsg::ListSessions => {
                let items = {
                    let map = sessions.read().await;
                    let mut list: Vec<MuxSessionInfo> =
                        map.values().map(|s| s.snapshot_info()).collect();
                    list.sort_by_key(|info| info.created_at_ms);
                    list
                };
                let _ = out_tx.send(MuxServerMsg::Sessions { items }).await;
            }
            MuxClientMsg::CreateSession {
                name,
                cols,
                rows,
                shell,
            } => match spawn_session(name, cols.max(1), rows.max(1), shell, ring_capacity) {
                Ok(handle) => {
                    let session_id = handle.id;
                    let session_name = handle.snapshot_info().name;
                    sessions.write().await.insert(session_id, handle);
                    let _ = out_tx
                        .send(MuxServerMsg::SessionCreated {
                            session_id,
                            name: session_name,
                        })
                        .await;
                }
                Err(err) => {
                    let _ = out_tx
                        .send(MuxServerMsg::Error {
                            message: format!("failed to spawn session: {err}"),
                        })
                        .await;
                }
            },
            MuxClientMsg::Attach {
                session_id,
                last_seen_seq,
            } => {
                let maybe_session = sessions.read().await.get(&session_id).cloned();
                let Some(session) = maybe_session else {
                    let _ = out_tx
                        .send(MuxServerMsg::Error {
                            message: format!("session {session_id} not found"),
                        })
                        .await;
                    continue;
                };

                // Replace any prior attachment from this same client connection.
                if let Some((prev_session, prev_task)) = attached.remove(&session_id) {
                    prev_task.abort();
                    decrement_attached(&prev_session);
                }

                // Subscribe BEFORE taking the ring snapshot so zero output frames are dropped.
                let mut rx = session.tx.subscribe();
                let (replay_chunks, cols, rows, sent_seq) = {
                    let mut state = session.state.lock().expect("session state lock poisoned");
                    state.info.attached_clients = state.info.attached_clients.saturating_add(1);
                    let chunks = state.ring.since(last_seen_seq);
                    let latest_replayed = chunks.last().map(|c| c.seq).unwrap_or(last_seen_seq);
                    (chunks, state.info.cols, state.info.rows, latest_replayed)
                };

                if out_tx
                    .send(MuxServerMsg::Attached {
                        session_id,
                        replay_chunks,
                        cols,
                        rows,
                    })
                    .await
                    .is_err()
                {
                    decrement_attached(&session);
                    break;
                }

                let fwd_tx = out_tx.clone();
                let fwd_task = tokio::spawn(async move {
                    loop {
                        match rx.recv().await {
                            Ok(LiveEvent::Output { seq, data }) => {
                                if seq <= sent_seq {
                                    continue;
                                }
                                let frame = MuxServerMsg::Output {
                                    session_id,
                                    seq,
                                    data_b64: BASE64.encode(&data),
                                };
                                if fwd_tx.send(frame).await.is_err() {
                                    break;
                                }
                            }
                            Ok(LiveEvent::Exited { code }) => {
                                let _ =
                                    fwd_tx.send(MuxServerMsg::Exited { session_id, code }).await;
                                break;
                            }
                            Err(broadcast::error::RecvError::Lagged(skipped)) => {
                                warn!(%session_id, skipped, "client output stream lagged");
                            }
                            Err(broadcast::error::RecvError::Closed) => break,
                        }
                    }
                });
                attached.insert(session_id, (session, fwd_task));
            }
            MuxClientMsg::Detach { session_id } => {
                if let Some((session, task)) = attached.remove(&session_id) {
                    task.abort();
                    decrement_attached(&session);
                }
            }
            MuxClientMsg::Input {
                session_id,
                data_b64,
            } => {
                let Ok(bytes) = BASE64.decode(data_b64.as_bytes()) else {
                    let _ = out_tx
                        .send(MuxServerMsg::Error {
                            message: "invalid base64 input payload".into(),
                        })
                        .await;
                    continue;
                };
                let maybe_session = sessions.read().await.get(&session_id).cloned();
                let Some(session) = maybe_session else {
                    let _ = out_tx
                        .send(MuxServerMsg::Error {
                            message: format!("session {session_id} not found"),
                        })
                        .await;
                    continue;
                };
                let writer = Arc::clone(&session.writer);
                let write_res = tokio::task::spawn_blocking(move || -> std::io::Result<()> {
                    let mut w = writer.lock().expect("pty writer lock poisoned");
                    w.write_all(&bytes)?;
                    w.flush()
                })
                .await;
                if let Ok(Err(err)) = write_res {
                    let _ = out_tx
                        .send(MuxServerMsg::Error {
                            message: format!("failed writing to PTY: {err}"),
                        })
                        .await;
                }
            }
            MuxClientMsg::Resize {
                session_id,
                cols,
                rows,
            } => {
                let maybe_session = sessions.read().await.get(&session_id).cloned();
                let Some(session) = maybe_session else {
                    let _ = out_tx
                        .send(MuxServerMsg::Error {
                            message: format!("session {session_id} not found"),
                        })
                        .await;
                    continue;
                };
                let cols = cols.max(1);
                let rows = rows.max(1);
                let master = Arc::clone(&session.master);
                let resize_res = tokio::task::spawn_blocking(move || {
                    let m = master.lock().expect("pty master lock poisoned");
                    m.resize(PtySize {
                        rows,
                        cols,
                        pixel_width: 0,
                        pixel_height: 0,
                    })
                })
                .await;
                match resize_res {
                    Ok(Ok(())) => {
                        let mut state = session.state.lock().expect("session state lock poisoned");
                        state.info.cols = cols;
                        state.info.rows = rows;
                    }
                    Ok(Err(err)) => {
                        let _ = out_tx
                            .send(MuxServerMsg::Error {
                                message: format!("resize failed: {err}"),
                            })
                            .await;
                    }
                    Err(err) => {
                        let _ = out_tx
                            .send(MuxServerMsg::Error {
                                message: format!("resize task panicked: {err}"),
                            })
                            .await;
                    }
                }
            }
            MuxClientMsg::KillSession { session_id } => {
                if let Some((session, task)) = attached.remove(&session_id) {
                    task.abort();
                    decrement_attached(&session);
                }
                let removed = sessions.write().await.remove(&session_id);
                if let Some(session) = removed {
                    let child = Arc::clone(&session.child);
                    let _ = tokio::task::spawn_blocking(move || {
                        let mut c = child.lock().expect("pty child lock poisoned");
                        let _ = c.kill();
                    })
                    .await;
                    let _ = session.tx.send(LiveEvent::Exited { code: None });
                    let _ = out_tx
                        .send(MuxServerMsg::Exited {
                            session_id,
                            code: None,
                        })
                        .await;
                } else {
                    let _ = out_tx
                        .send(MuxServerMsg::Error {
                            message: format!("session {session_id} not found"),
                        })
                        .await;
                }
            }
        }
    }

    // Client disconnected: detach cleanly, keeping all PTY sessions alive.
    for (_id, (session, task)) in attached.drain() {
        task.abort();
        decrement_attached(&session);
    }
    drop(out_tx);
    let _ = writer_task.await;
    Ok(())
}
