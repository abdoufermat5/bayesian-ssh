//! Async Unix domain socket client for `bssh-mux`.

use crate::protocol::{
    MuxClientMsg, MuxServerMsg, MuxSessionInfo, ReplayChunk, compute_auth_hmac, generate_nonce,
    read_frame_with_buf, write_frame_with_buf,
};
use crate::server::token_path_for_socket;
use anyhow::{Context, Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use std::path::Path;
use std::sync::Arc;
use tokio::io::BufReader;
use tokio::net::UnixStream;
use tokio::net::unix::OwnedWriteHalf;
use tokio::sync::{Mutex, mpsc, oneshot};
use tokio::task::JoinHandle;
use uuid::Uuid;

const EVENT_CHANNEL_CAPACITY: usize = 512;
const SOCKET_READ_BUF_BYTES: usize = 64 * 1024;
const SOCKET_WRITE_SCRATCH_INIT: usize = 8 * 1024;

struct FramedWriter {
    half: OwnedWriteHalf,
    scratch: Vec<u8>,
}

impl FramedWriter {
    fn new(half: OwnedWriteHalf) -> Self {
        Self {
            half,
            scratch: Vec::with_capacity(SOCKET_WRITE_SCRATCH_INIT),
        }
    }

    async fn write_frame(
        &mut self,
        msg: &MuxClientMsg,
    ) -> Result<(), crate::protocol::ProtocolError> {
        write_frame_with_buf(&mut self.half, msg, &mut self.scratch).await
    }
}

/// Snapshot returned after attaching to a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachedSession {
    pub session_id: Uuid,
    pub replay_chunks: Vec<ReplayChunk>,
    pub cols: u16,
    pub rows: u16,
}

/// Asynchronous streamed event from an attached session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MuxEvent {
    Output {
        session_id: Uuid,
        seq: u64,
        data: Vec<u8>,
    },
    Exited {
        session_id: Uuid,
        code: Option<i32>,
    },
}

struct PendingReply {
    expects_exited: bool,
    tx: oneshot::Sender<MuxServerMsg>,
}

/// Authenticated client connection to a local `bssh-mux` daemon.
pub struct MuxClient {
    writer: Mutex<FramedWriter>,
    rpc_lock: Mutex<()>,
    pending_reply: Arc<Mutex<Option<PendingReply>>>,
    event_rx: Mutex<Option<mpsc::Receiver<MuxEvent>>>,
    reader_task: JoinHandle<()>,
}

impl MuxClient {
    /// Connect to `socket_path` and authenticate using the paired `.token` file.
    pub async fn connect(socket_path: &Path) -> Result<Self> {
        let token_path = token_path_for_socket(socket_path);
        let token = std::fs::read_to_string(&token_path)
            .with_context(|| format!("reading mux token {}", token_path.display()))?;
        Self::connect_with_token(socket_path, token.trim()).await
    }

    /// Connect to `socket_path` and authenticate with an explicit shared token.
    pub async fn connect_with_token(socket_path: &Path, token: &str) -> Result<Self> {
        let stream = UnixStream::connect(socket_path)
            .await
            .with_context(|| format!("connecting to bssh-mux socket {}", socket_path.display()))?;
        let (raw_reader, raw_writer) = stream.into_split();
        let mut reader = BufReader::with_capacity(SOCKET_READ_BUF_BYTES, raw_reader);
        let mut read_buf = Vec::with_capacity(SOCKET_WRITE_SCRATCH_INIT);
        let mut writer = FramedWriter::new(raw_writer);

        let nonce = generate_nonce();
        let token_hmac = compute_auth_hmac(token.as_bytes(), &nonce);
        writer
            .write_frame(&MuxClientMsg::Auth { token_hmac, nonce })
            .await?;

        match read_frame_with_buf::<_, MuxServerMsg>(&mut reader, &mut read_buf).await? {
            Some(MuxServerMsg::AuthOk) => {}
            Some(MuxServerMsg::AuthErr { reason }) => bail!("mux auth rejected: {reason}"),
            Some(other) => bail!("unexpected handshake response: {other:?}"),
            None => bail!("mux daemon closed connection during auth handshake"),
        }

        let pending_reply: Arc<Mutex<Option<PendingReply>>> = Arc::new(Mutex::new(None));
        let (event_tx, event_rx) = mpsc::channel(EVENT_CHANNEL_CAPACITY);

        let reader_pending = Arc::clone(&pending_reply);
        let reader_task = tokio::spawn(async move {
            let mut pending_replay: Vec<ReplayChunk> = Vec::new();
            loop {
                match read_frame_with_buf::<_, MuxServerMsg>(&mut reader, &mut read_buf).await {
                    Ok(Some(MuxServerMsg::Output {
                        session_id,
                        seq,
                        data_b64,
                    })) => {
                        if let Ok(data) = BASE64.decode(data_b64.as_bytes())
                            && event_tx
                                .send(MuxEvent::Output {
                                    session_id,
                                    seq,
                                    data,
                                })
                                .await
                                .is_err()
                        {
                            break;
                        }
                    }
                    Ok(Some(MuxServerMsg::Exited { session_id, code })) => {
                        let delivered_to_rpc = {
                            let mut guard = reader_pending.lock().await;
                            if guard.as_ref().is_some_and(|p| p.expects_exited) {
                                if let Some(pending) = guard.take() {
                                    let _ =
                                        pending.tx.send(MuxServerMsg::Exited { session_id, code });
                                }
                                true
                            } else {
                                false
                            }
                        };
                        if !delivered_to_rpc {
                            let _ = event_tx.send(MuxEvent::Exited { session_id, code }).await;
                        }
                    }
                    Ok(Some(MuxServerMsg::ReplayBatch { chunks, .. })) => {
                        pending_replay.extend(chunks);
                    }
                    Ok(Some(MuxServerMsg::Attached {
                        session_id,
                        mut replay_chunks,
                        cols,
                        rows,
                    })) => {
                        if !pending_replay.is_empty() {
                            pending_replay.append(&mut replay_chunks);
                            replay_chunks = std::mem::take(&mut pending_replay);
                        }
                        if let Some(pending) = reader_pending.lock().await.take() {
                            let _ = pending.tx.send(MuxServerMsg::Attached {
                                session_id,
                                replay_chunks,
                                cols,
                                rows,
                            });
                        }
                    }
                    Ok(Some(reply)) => {
                        pending_replay.clear();
                        if let Some(pending) = reader_pending.lock().await.take() {
                            let _ = pending.tx.send(reply);
                        }
                    }
                    Ok(None) | Err(_) => {
                        // Drop any waiting RPC sender so callers unblock immediately.
                        pending_replay.clear();
                        let _ = reader_pending.lock().await.take();
                        break;
                    }
                }
            }
        });

        Ok(Self {
            writer: Mutex::new(writer),
            rpc_lock: Mutex::new(()),
            pending_reply,
            event_rx: Mutex::new(Some(event_rx)),
            reader_task,
        })
    }

    /// Take ownership of the async event receiver (for `tokio::select!` loops).
    pub async fn take_event_rx(&self) -> Option<mpsc::Receiver<MuxEvent>> {
        self.event_rx.lock().await.take()
    }

    /// Spawn a new persistent PTY session and return its UUID.
    pub async fn create_session(
        &self,
        name: &str,
        cols: u16,
        rows: u16,
        shell: Option<String>,
    ) -> Result<Uuid> {
        let reply = self
            .rpc(MuxClientMsg::CreateSession {
                name: name.to_string(),
                cols,
                rows,
                shell,
            })
            .await?;
        match reply {
            MuxServerMsg::SessionCreated { session_id, .. } => Ok(session_id),
            MuxServerMsg::Error { message } => bail!("{message}"),
            other => bail!("unexpected create_session response: {other:?}"),
        }
    }

    /// Attach to an existing session, requesting scrollback chunks strictly newer than `last_seen_seq`.
    pub async fn attach(&self, session_id: Uuid, last_seen_seq: u64) -> Result<AttachedSession> {
        let reply = self
            .rpc(MuxClientMsg::Attach {
                session_id,
                last_seen_seq,
            })
            .await?;
        match reply {
            MuxServerMsg::Attached {
                session_id,
                replay_chunks,
                cols,
                rows,
            } => Ok(AttachedSession {
                session_id,
                replay_chunks,
                cols,
                rows,
            }),
            MuxServerMsg::Error { message } => bail!("{message}"),
            other => bail!("unexpected attach response: {other:?}"),
        }
    }

    /// Detach from a session without terminating it.
    pub async fn detach(&self, session_id: Uuid) -> Result<()> {
        self.send_only(MuxClientMsg::Detach { session_id }).await
    }

    /// Send raw input bytes to a session's PTY.
    pub async fn send_input(&self, session_id: Uuid, data: &[u8]) -> Result<()> {
        self.send_only(MuxClientMsg::Input {
            session_id,
            data_b64: BASE64.encode(data),
        })
        .await
    }

    /// Notify a session's PTY of a terminal resize.
    pub async fn resize(&self, session_id: Uuid, cols: u16, rows: u16) -> Result<()> {
        self.send_only(MuxClientMsg::Resize {
            session_id,
            cols,
            rows,
        })
        .await
    }

    /// List all sessions currently tracked by the daemon.
    pub async fn list_sessions(&self) -> Result<Vec<MuxSessionInfo>> {
        let reply = self.rpc(MuxClientMsg::ListSessions).await?;
        match reply {
            MuxServerMsg::Sessions { items } => Ok(items),
            MuxServerMsg::Error { message } => bail!("{message}"),
            other => bail!("unexpected list_sessions response: {other:?}"),
        }
    }

    /// Terminate a session and kill its child process.
    pub async fn kill_session(&self, session_id: Uuid) -> Result<()> {
        let reply = self.rpc(MuxClientMsg::KillSession { session_id }).await?;
        match reply {
            MuxServerMsg::Exited { .. } => Ok(()),
            MuxServerMsg::Error { message } => bail!("{message}"),
            other => bail!("unexpected kill_session response: {other:?}"),
        }
    }

    /// Send a keepalive ping and await pong.
    pub async fn ping(&self) -> Result<()> {
        match self.rpc(MuxClientMsg::Ping).await? {
            MuxServerMsg::Pong => Ok(()),
            MuxServerMsg::Error { message } => bail!("{message}"),
            other => bail!("unexpected ping response: {other:?}"),
        }
    }

    async fn send_only(&self, msg: MuxClientMsg) -> Result<()> {
        let mut writer = self.writer.lock().await;
        writer.write_frame(&msg).await?;
        Ok(())
    }

    async fn rpc(&self, msg: MuxClientMsg) -> Result<MuxServerMsg> {
        let _guard = self.rpc_lock.lock().await;
        let expects_exited = matches!(msg, MuxClientMsg::KillSession { .. });
        let (tx, rx) = oneshot::channel();
        *self.pending_reply.lock().await = Some(PendingReply { expects_exited, tx });
        {
            let mut writer = self.writer.lock().await;
            if let Err(err) = writer.write_frame(&msg).await {
                let _ = self.pending_reply.lock().await.take();
                return Err(err.into());
            }
        }
        rx.await
            .context("mux daemon closed connection before replying")
    }
}

impl Drop for MuxClient {
    fn drop(&mut self) {
        self.reader_task.abort();
    }
}
