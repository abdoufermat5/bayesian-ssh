//! Unix domain socket daemon managing persistent PTY sessions for `bssh-mux`.
//!
//! Sessions survive client disconnects and keep streaming PTY output into their
//! bounded [`ScrollbackRing`] until explicitly killed or the child shell exits.

use crate::protocol::{
    MuxClientMsg, MuxServerMsg, MuxSessionInfo, generate_secret_token, now_millis, read_frame,
    verify_auth_hmac, write_frame,
};
use crate::ring::{DEFAULT_RING_CAPACITY_BYTES, ScrollbackRing};
use anyhow::{Context, Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{RwLock, broadcast, mpsc};
use tokio::task::JoinHandle;
use tracing::{debug, info, warn};
use uuid::Uuid;

const AUTH_TIMEOUT: Duration = Duration::from_secs(10);
const BROADCAST_CAPACITY: usize = 512;
const OUTBOUND_CHANNEL_CAPACITY: usize = 512;
const PTY_READ_CHUNK_BYTES: usize = 4096;

/// Default runtime directory: `$XDG_RUNTIME_DIR/bssh-mux` or `~/.local/state/bssh-mux`.
pub fn default_runtime_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_RUNTIME_DIR")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("bssh-mux");
    }
    if let Some(home) = std::env::var_os("HOME")
        && !home.is_empty()
    {
        return PathBuf::from(home).join(".local/state/bssh-mux");
    }
    std::env::temp_dir().join("bssh-mux")
}

/// Default Unix domain socket path for `bssh-mux`.
pub fn default_socket_path() -> PathBuf {
    default_runtime_dir().join("bssh-mux.sock")
}

/// Derive the paired authentication token path for a given socket path.
pub fn token_path_for_socket(socket_path: &Path) -> PathBuf {
    socket_path.with_extension("token")
}

/// Persistent `bssh-mux` daemon state.
pub struct MuxServer {
    socket_path: PathBuf,
    token_path: PathBuf,
    ring_capacity: usize,
    sessions: Arc<RwLock<HashMap<Uuid, Arc<SessionHandle>>>>,
}

#[derive(Clone)]
enum LiveEvent {
    Output { seq: u64, data: Vec<u8> },
    Exited { code: Option<i32> },
}

struct SessionState {
    info: MuxSessionInfo,
    ring: ScrollbackRing,
}

struct SessionHandle {
    id: Uuid,
    state: Arc<Mutex<SessionState>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    master: Arc<Mutex<Box<dyn MasterPty + Send>>>,
    child: Arc<Mutex<Box<dyn Child + Send + Sync>>>,
    tx: broadcast::Sender<LiveEvent>,
}

impl SessionHandle {
    fn snapshot_info(&self) -> MuxSessionInfo {
        let state = self.state.lock().expect("session state lock poisoned");
        let mut info = state.info.clone();
        info.latest_seq = state.ring.latest_seq();
        info.last_cwd = state.ring.last_cwd().map(str::to_string);
        info.last_command_marker = state.ring.last_osc133().map(|m| m.as_label());
        info
    }
}

impl MuxServer {
    /// Construct a new server bound to `socket_path` with default 4 MiB rings.
    pub fn new(socket_path: PathBuf) -> Self {
        let token_path = token_path_for_socket(&socket_path);
        Self {
            socket_path,
            token_path,
            ring_capacity: DEFAULT_RING_CAPACITY_BYTES,
            sessions: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Override the per-session scrollback ring capacity in bytes.
    pub fn with_ring_capacity(mut self, capacity_bytes: usize) -> Self {
        self.ring_capacity = capacity_bytes;
        self
    }

    /// Path to the daemon's Unix domain socket.
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// Path to the daemon's `0600` authentication token file.
    pub fn token_path(&self) -> &Path {
        &self.token_path
    }

    /// Start the daemon and serve until SIGINT / SIGTERM.
    pub async fn run(&self) -> Result<()> {
        if let Some(parent) = self.socket_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating runtime directory {}", parent.display()))?;
            set_mode(parent, 0o700)?;
        }

        prepare_socket_path(&self.socket_path).await?;

        let token = generate_secret_token();
        write_secure_token(&self.token_path, &token)?;

        let listener = UnixListener::bind(&self.socket_path)
            .with_context(|| format!("binding Unix socket {}", self.socket_path.display()))?;
        set_mode(&self.socket_path, 0o600)?;

        info!(
            socket = %self.socket_path.display(),
            token_file = %self.token_path.display(),
            "bssh-mux daemon listening"
        );

        let token = Arc::new(token);
        let result = self.accept_loop(listener, token).await;

        let _ = std::fs::remove_file(&self.socket_path);
        result
    }

    async fn accept_loop(&self, listener: UnixListener, token: Arc<String>) -> Result<()> {
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    match accepted {
                        Ok((stream, _addr)) => {
                            let sessions = Arc::clone(&self.sessions);
                            let token = Arc::clone(&token);
                            let ring_capacity = self.ring_capacity;
                            tokio::spawn(async move {
                                if let Err(err) = handle_connection(
                                    stream,
                                    token,
                                    sessions,
                                    ring_capacity,
                                ).await {
                                    debug!(error = %err, "client connection ended");
                                }
                            });
                        }
                        Err(err) => {
                            warn!(error = %err, "accept failed");
                        }
                    }
                }
                _ = shutdown_signal() => {
                    info!("shutdown signal received; stopping bssh-mux daemon");
                    break;
                }
            }
        }
        Ok(())
    }
}

async fn handle_connection(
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

fn decrement_attached(session: &SessionHandle) {
    let mut state = session.state.lock().expect("session state lock poisoned");
    state.info.attached_clients = state.info.attached_clients.saturating_sub(1);
}

fn spawn_session(
    name: String,
    cols: u16,
    rows: u16,
    shell: Option<String>,
    ring_capacity: usize,
) -> Result<Arc<SessionHandle>> {
    let shell_cmd = shell
        .filter(|s| !s.trim().is_empty())
        .or_else(|| std::env::var("SHELL").ok().filter(|s| !s.trim().is_empty()))
        .unwrap_or_else(|| "/bin/sh".to_string());

    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| anyhow::anyhow!("openpty failed: {e}"))?;

    let mut cmd = CommandBuilder::new(&shell_cmd);
    cmd.env("TERM", "xterm-256color");
    let child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| anyhow::anyhow!("spawning {shell_cmd} failed: {e}"))?;
    // Drop slave immediately so the master receives EOF when the child exits.
    drop(pair.slave);

    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|e| anyhow::anyhow!("cloning PTY reader failed: {e}"))?;
    let writer = pair
        .master
        .take_writer()
        .map_err(|e| anyhow::anyhow!("taking PTY writer failed: {e}"))?;

    let id = Uuid::new_v4();
    let (tx, _rx) = broadcast::channel(BROADCAST_CAPACITY);
    let state = Arc::new(Mutex::new(SessionState {
        info: MuxSessionInfo {
            id,
            name,
            cols,
            rows,
            created_at_ms: now_millis(),
            alive: true,
            exit_code: None,
            latest_seq: 0,
            last_cwd: None,
            last_command_marker: None,
            attached_clients: 0,
        },
        ring: ScrollbackRing::new(ring_capacity),
    }));
    let child = Arc::new(Mutex::new(child));

    let handle = Arc::new(SessionHandle {
        id,
        state: Arc::clone(&state),
        writer: Arc::new(Mutex::new(writer)),
        master: Arc::new(Mutex::new(pair.master)),
        child: Arc::clone(&child),
        tx: tx.clone(),
    });

    // Dedicated OS thread pumps PTY output into the scrollback ring and broadcasts live events.
    std::thread::Builder::new()
        .name(format!("bssh-mux-pty-{id}"))
        .spawn(move || {
            let mut buf = vec![0u8; PTY_READ_CHUNK_BYTES];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let data = buf[..n].to_vec();
                        let seq = {
                            let mut st = state.lock().expect("session state lock poisoned");
                            let seq = st.ring.push(data.clone());
                            st.info.latest_seq = seq;
                            seq
                        };
                        let _ = tx.send(LiveEvent::Output { seq, data });
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }

            let exit_code = {
                let mut c = child.lock().expect("pty child lock poisoned");
                c.try_wait()
                    .ok()
                    .flatten()
                    .or_else(|| c.wait().ok())
                    .map(|status| status.exit_code() as i32)
            };
            {
                let mut st = state.lock().expect("session state lock poisoned");
                st.info.alive = false;
                st.info.exit_code = exit_code;
            }
            let _ = tx.send(LiveEvent::Exited { code: exit_code });
        })
        .context("spawning PTY reader thread")?;

    Ok(handle)
}

async fn prepare_socket_path(socket_path: &Path) -> Result<()> {
    if !socket_path.exists() {
        return Ok(());
    }
    if UnixStream::connect(socket_path).await.is_ok() {
        bail!(
            "bssh-mux daemon already listening on {}",
            socket_path.display()
        );
    }
    std::fs::remove_file(socket_path)
        .with_context(|| format!("removing stale socket {}", socket_path.display()))?;
    Ok(())
}

fn write_secure_token(path: &Path, token: &str) -> Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options
        .open(path)
        .with_context(|| format!("creating token file {}", path.display()))?;
    set_mode(path, 0o600)?;
    file.write_all(token.as_bytes())?;
    file.write_all(b"\n")?;
    file.flush()?;
    Ok(())
}

fn set_mode(path: &Path, mode: u32) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .with_context(|| format!("setting mode {:o} on {}", mode, path.display()))?;
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
    }
    Ok(())
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate()).expect("installing SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = sigterm.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
