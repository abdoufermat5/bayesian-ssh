//! Per-client protocol framing and command dispatch for `bssh-mux`.

use super::session::{LiveEvent, SessionHandle, SessionState, decrement_attached, spawn_session};
use crate::protocol::{
    MAX_REPLAY_BATCH_RAW_BYTES, MuxClientMsg, MuxServerMsg, MuxSessionInfo, batch_replay_chunks,
    read_frame_with_buf, verify_auth_hmac, write_frame_with_buf,
};
use anyhow::{Context, Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::BufReader;
use tokio::net::UnixStream;
use tokio::sync::{RwLock, broadcast, mpsc};
use tokio::task::JoinHandle;
use tracing::warn;
use uuid::Uuid;

const AUTH_TIMEOUT: Duration = Duration::from_secs(10);
const OUTBOUND_CHANNEL_CAPACITY: usize = 512;
const SOCKET_READ_BUF_BYTES: usize = 64 * 1024;
const SCRATCH_INIT_BYTES: usize = 8 * 1024;

async fn forward_session_events(
    session_id: Uuid,
    state: Arc<Mutex<SessionState>>,
    mut rx: broadcast::Receiver<LiveEvent>,
    fwd_tx: mpsc::Sender<MuxServerMsg>,
    mut last_sent_seq: u64,
) {
    loop {
        match rx.recv().await {
            Ok(LiveEvent::Output { seq, data }) => {
                if seq <= last_sent_seq {
                    continue;
                }
                for piece in data.chunks(MAX_REPLAY_BATCH_RAW_BYTES) {
                    let frame = MuxServerMsg::Output {
                        session_id,
                        seq,
                        data_b64: BASE64.encode(piece),
                    };
                    if fwd_tx.send(frame).await.is_err() {
                        return;
                    }
                }
                last_sent_seq = seq;
            }
            Ok(LiveEvent::Exited { code }) => {
                let _ = fwd_tx.send(MuxServerMsg::Exited { session_id, code }).await;
                break;
            }
            Err(broadcast::error::RecvError::Lagged(skipped)) => {
                warn!(
                    %session_id,
                    skipped,
                    last_sent_seq,
                    "client output stream lagged; resyncing missed chunks from scrollback ring"
                );
                let missed = {
                    let st = state.lock().expect("session state lock poisoned");
                    st.ring.since(last_sent_seq)
                };
                for chunk in missed {
                    if chunk.seq <= last_sent_seq {
                        continue;
                    }
                    for piece in chunk.data.chunks(MAX_REPLAY_BATCH_RAW_BYTES) {
                        let frame = MuxServerMsg::Output {
                            session_id,
                            seq: chunk.seq,
                            data_b64: BASE64.encode(piece),
                        };
                        if fwd_tx.send(frame).await.is_err() {
                            return;
                        }
                    }
                    last_sent_seq = chunk.seq;
                }
            }
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}

pub(super) async fn handle_connection(
    stream: UnixStream,
    token: Arc<String>,
    sessions: Arc<RwLock<HashMap<Uuid, Arc<SessionHandle>>>>,
    ring_capacity: usize,
) -> Result<()> {
    let (raw_reader, mut writer) = stream.into_split();
    let mut reader = BufReader::with_capacity(SOCKET_READ_BUF_BYTES, raw_reader);
    let mut read_buf = Vec::with_capacity(SCRATCH_INIT_BYTES);
    let mut write_buf = Vec::with_capacity(SCRATCH_INIT_BYTES);

    // First frame must be a valid HMAC-authenticated Auth message.
    let auth_frame = tokio::time::timeout(
        AUTH_TIMEOUT,
        read_frame_with_buf::<_, MuxClientMsg>(&mut reader, &mut read_buf),
    )
    .await
    .context("auth handshake timed out")??;

    match auth_frame {
        Some(MuxClientMsg::Auth { token_hmac, nonce })
            if verify_auth_hmac(token.as_bytes(), &nonce, &token_hmac) =>
        {
            write_frame_with_buf(&mut writer, &MuxServerMsg::AuthOk, &mut write_buf).await?;
        }
        Some(MuxClientMsg::Auth { .. }) => {
            let _ = write_frame_with_buf(
                &mut writer,
                &MuxServerMsg::AuthErr {
                    reason: "invalid authentication tag".into(),
                },
                &mut write_buf,
            )
            .await;
            bail!("client authentication failed");
        }
        Some(_) => {
            let _ = write_frame_with_buf(
                &mut writer,
                &MuxServerMsg::AuthErr {
                    reason: "expected auth frame first".into(),
                },
                &mut write_buf,
            )
            .await;
            bail!("client sent non-auth message before handshake");
        }
        None => return Ok(()),
    }

    let (out_tx, mut out_rx) = mpsc::channel::<MuxServerMsg>(OUTBOUND_CHANNEL_CAPACITY);
    let writer_task = tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            if write_frame_with_buf(&mut writer, &msg, &mut write_buf)
                .await
                .is_err()
            {
                break;
            }
        }
    });

    let mut attached: HashMap<Uuid, (Arc<SessionHandle>, JoinHandle<()>)> = HashMap::new();

    while let Some(msg) = read_frame_with_buf::<_, MuxClientMsg>(&mut reader, &mut read_buf).await?
    {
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
                let rx = session.tx.subscribe();
                let (replay_chunks, cols, rows, sent_seq) = {
                    let mut state = session.state.lock().expect("session state lock poisoned");
                    state.info.attached_clients = state.info.attached_clients.saturating_add(1);
                    let chunks = state.ring.since(last_seen_seq);
                    let latest_replayed = chunks.last().map(|c| c.seq).unwrap_or(last_seen_seq);
                    (chunks, state.info.cols, state.info.rows, latest_replayed)
                };

                let mut batches = batch_replay_chunks(replay_chunks);
                let final_batch = batches.pop().unwrap_or_default();
                let mut send_failed = false;
                for chunks in batches {
                    if out_tx
                        .send(MuxServerMsg::ReplayBatch { session_id, chunks })
                        .await
                        .is_err()
                    {
                        send_failed = true;
                        break;
                    }
                }
                if send_failed
                    || out_tx
                        .send(MuxServerMsg::Attached {
                            session_id,
                            replay_chunks: final_batch,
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
                let fwd_state = Arc::clone(&session.state);
                let fwd_task = tokio::spawn(forward_session_events(
                    session_id, fwd_state, rx, fwd_tx, sent_seq,
                ));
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
                if let Err(err) = session.write_pty(bytes).await {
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
                match session.resize_pty(cols, rows).await {
                    Ok(()) => {
                        let mut state = session.state.lock().expect("session state lock poisoned");
                        state.info.cols = cols;
                        state.info.rows = rows;
                    }
                    Err(err) => {
                        let _ = out_tx
                            .send(MuxServerMsg::Error {
                                message: format!("resize failed: {err}"),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ring::ScrollbackRing;

    #[tokio::test]
    async fn lagged_broadcast_receiver_resyncs_missing_chunks_from_ring() {
        let session_id = Uuid::new_v4();
        let state = Arc::new(Mutex::new(SessionState {
            info: MuxSessionInfo {
                id: session_id,
                name: "lag-test".into(),
                cols: 80,
                rows: 24,
                created_at_ms: 0,
                alive: true,
                exit_code: None,
                latest_seq: 0,
                last_cwd: None,
                last_command_marker: None,
                attached_clients: 1,
            },
            ring: ScrollbackRing::new(1024 * 1024),
        }));

        // Small broadcast capacity guarantees RecvError::Lagged when 24 chunks burst.
        let (tx, rx) = broadcast::channel(4);
        let (fwd_tx, mut fwd_rx) = mpsc::channel(64);

        for i in 1..=24u64 {
            let payload: Arc<[u8]> = Arc::from(format!("chunk-{i:02}\n").into_bytes());
            let seq = {
                let mut st = state.lock().unwrap();
                let seq = st.ring.push(Arc::clone(&payload));
                st.info.latest_seq = seq;
                seq
            };
            let _ = tx.send(LiveEvent::Output { seq, data: payload });
        }
        let _ = tx.send(LiveEvent::Exited { code: Some(0) });

        let task = tokio::spawn(forward_session_events(
            session_id,
            Arc::clone(&state),
            rx,
            fwd_tx,
            0,
        ));

        let mut received_seqs = Vec::new();
        let mut combined = Vec::new();
        let mut saw_exit = None;
        while let Some(msg) = fwd_rx.recv().await {
            match msg {
                MuxServerMsg::Output { seq, data_b64, .. } => {
                    received_seqs.push(seq);
                    combined.extend_from_slice(&BASE64.decode(data_b64.as_bytes()).unwrap());
                }
                MuxServerMsg::Exited { code, .. } => {
                    saw_exit = Some(code);
                }
                other => panic!("unexpected frame: {other:?}"),
            }
        }
        task.await.unwrap();

        let expected_seqs: Vec<u64> = (1..=24).collect();
        assert_eq!(
            received_seqs, expected_seqs,
            "all lagged chunks must be recovered in order with zero drops or duplicates"
        );
        let expected_text: String = (1..=24).map(|i| format!("chunk-{i:02}\n")).collect();
        assert_eq!(String::from_utf8(combined).unwrap(), expected_text);
        assert_eq!(saw_exit, Some(Some(0)));
    }
}
