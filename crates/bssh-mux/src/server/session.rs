//! Persistent PTY session lifecycle and scrollback pump for `bssh-mux`.

use crate::protocol::{MuxSessionInfo, now_millis};
use crate::ring::ScrollbackRing;
use anyhow::{Context, Result};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::io::Read;
use std::io::Write;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;
use uuid::Uuid;

const BROADCAST_CAPACITY: usize = 512;
const PTY_READ_CHUNK_BYTES: usize = 4096;

#[derive(Clone)]
pub(super) enum LiveEvent {
    Output { seq: u64, data: Vec<u8> },
    Exited { code: Option<i32> },
}

pub(super) struct SessionState {
    pub(super) info: MuxSessionInfo,
    pub(super) ring: ScrollbackRing,
}

pub(super) struct SessionHandle {
    pub(super) id: Uuid,
    pub(super) state: Arc<Mutex<SessionState>>,
    pub(super) writer: Arc<Mutex<Box<dyn Write + Send>>>,
    pub(super) master: Arc<Mutex<Box<dyn MasterPty + Send>>>,
    pub(super) child: Arc<Mutex<Box<dyn Child + Send + Sync>>>,
    pub(super) tx: broadcast::Sender<LiveEvent>,
}

impl SessionHandle {
    pub(super) fn snapshot_info(&self) -> MuxSessionInfo {
        let state = self.state.lock().expect("session state lock poisoned");
        let mut info = state.info.clone();
        info.latest_seq = state.ring.latest_seq();
        info.last_cwd = state.ring.last_cwd().map(str::to_string);
        info.last_command_marker = state.ring.last_osc133().map(|m| m.as_label());
        info
    }
}

pub(super) fn decrement_attached(session: &SessionHandle) {
    let mut state = session.state.lock().expect("session state lock poisoned");
    state.info.attached_clients = state.info.attached_clients.saturating_sub(1);
}

pub(super) fn spawn_session(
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
