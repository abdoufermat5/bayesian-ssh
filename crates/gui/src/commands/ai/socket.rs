//! Discovery of, and sessions on, the run sockets (Unix only).

use super::hub::{AiHub, RunHello};
use super::types::HandoffRequest;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use bayesian_ssh::config::AppConfig;
use bayesian_ssh::services::ai::ai_dir;
use bayesian_ssh::services::ai::ipc::{ClientMsg, IPC_VERSION, ServerMsg};
use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::mpsc::unbounded_channel;
use tokio::task::JoinHandle;
use uuid::Uuid;

/// How the desktop introduces itself in `ClientMsg::Hello`.
const CLIENT_NAME: &str = "bssh-desktop";
/// Fallback poll when directory notifications are unavailable.
const SCAN_INTERVAL: Duration = Duration::from_millis(250);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// Maximum size of a single JSONL IPC line accepted from a run socket (1 MiB).
const MAX_IPC_LINE_BYTES: usize = 1024 * 1024;

enum Slot {
    /// A session task owns the socket.
    Live(JoinHandle<()>),
    /// Connecting failed: skipped until the socket file changes.
    Dead(Option<SystemTime>),
}

/// Tracks which `*.sock` files already have a session.
#[derive(Default)]
pub struct Discovery {
    slots: HashMap<PathBuf, Slot>,
}

impl Discovery {
    /// Drop every session. Used when the active environment changes.
    pub fn reset(&mut self) {
        for (_, slot) in self.slots.drain() {
            if let Slot::Live(handle) = slot {
                handle.abort();
            }
        }
    }

    /// One pass over `<ai_dir>/runs`: connects to sockets without a session.
    pub async fn scan(&mut self, hub: &Arc<AiHub>, runs_dir: &Path) {
        let dir = runs_dir.to_path_buf();
        let listed: Option<Vec<(PathBuf, Option<SystemTime>)>> =
            tokio::task::spawn_blocking(move || {
                let mut out = Vec::new();
                let my_uid = current_euid();
                // Verify runs_dir itself is a real directory owned by us with no group/world write.
                let Ok(dir_meta) = std::fs::symlink_metadata(&dir) else {
                    return None;
                };
                if !dir_meta.file_type().is_dir() || !owned_by_and_private(&dir_meta, my_uid, true)
                {
                    return None;
                }
                if let Ok(entries) = std::fs::read_dir(&dir) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if path.extension().is_some_and(|e| e == "sock") {
                            use std::os::unix::fs::FileTypeExt;
                            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                                continue;
                            };
                            if !meta.file_type().is_socket()
                                || !owned_by_and_private(&meta, my_uid, false)
                            {
                                continue;
                            }
                            let seen = meta.modified().ok();
                            out.push((path, seen));
                        }
                    }
                }
                Some(out)
            })
            .await
            .ok()
            .flatten();
        let Some(found) = listed else {
            self.slots.retain(|path, slot| {
                if path.parent() == Some(runs_dir) {
                    return true;
                }
                if let Slot::Live(handle) = slot {
                    handle.abort();
                }
                false
            });
            return;
        };

        let found_set: HashSet<PathBuf> = found.iter().map(|(p, _)| p.clone()).collect();
        self.slots.retain(|path, slot| {
            let under_active = path.parent() == Some(runs_dir);
            if !under_active {
                if let Slot::Live(handle) = slot {
                    handle.abort();
                }
                return false;
            }
            match slot {
                Slot::Live(handle) => !handle.is_finished() || found_set.contains(path),
                Slot::Dead(_) => found_set.contains(path),
            }
        });
        let live_ids: HashSet<String> = found
            .iter()
            .filter_map(|(path, _)| {
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .map(ToOwned::to_owned)
            })
            .collect();
        for (path, seen_mtime) in found {
            match self.slots.get(&path) {
                Some(Slot::Live(handle)) if !handle.is_finished() => continue,
                Some(Slot::Dead(seen)) if *seen == seen_mtime => continue,
                _ => {}
            }
            let stream = tokio::time::timeout(CONNECT_TIMEOUT, UnixStream::connect(&path)).await;
            match stream {
                Ok(Ok(stream)) => {
                    let my_uid = current_euid();
                    let peer_ok = stream.peer_cred().is_ok_and(|c| c.uid() == my_uid);
                    if !peer_ok {
                        tracing::warn!(path = %path.display(), "rejecting ai socket owned by another uid");
                        self.slots.insert(path, Slot::Dead(seen_mtime));
                        continue;
                    }
                    let hub = Arc::clone(hub);
                    let handle = tokio::spawn(session(hub, stream));
                    self.slots.insert(path, Slot::Live(handle));
                }
                other => {
                    // Left behind by a process that died, or not ours.
                    tracing::debug!(path = %path.display(), "ai socket not reachable: {other:?}");
                    self.slots.insert(path, Slot::Dead(seen_mtime));
                }
            }
        }

        hub.forget_absent(&live_ids);
    }
}

fn current_euid() -> u32 {
    // SAFETY: geteuid() is always safe to call and has no preconditions.
    unsafe { libc::geteuid() }
}

fn owned_by_and_private(meta: &std::fs::Metadata, uid: u32, check_dir_mode: bool) -> bool {
    use std::os::unix::fs::MetadataExt;
    if meta.uid() != uid {
        return false;
    }
    if check_dir_mode && (meta.mode() & 0o002 != 0) {
        return false;
    }
    true
}

fn encode(msg: &ClientMsg) -> Option<Vec<u8>> {
    let mut line = serde_json::to_vec(msg).ok()?;
    line.push(b'\n');
    Some(line)
}

enum BoundedLine {
    Line(String),
    Eof,
    TooLong,
}

async fn read_bounded_line<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> std::io::Result<BoundedLine> {
    let mut buf = Vec::new();
    let n = reader
        .take((max_bytes + 1) as u64)
        .read_until(b'\n', &mut buf)
        .await?;
    if n == 0 {
        return Ok(BoundedLine::Eof);
    }
    if buf.len() > max_bytes {
        return Ok(BoundedLine::TooLong);
    }
    while matches!(buf.last(), Some(b'\n' | b'\r')) {
        buf.pop();
    }
    let line = String::from_utf8(buf)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    Ok(BoundedLine::Line(line))
}

#[derive(Deserialize)]
struct RawHandoff {
    #[serde(default, alias = "handoff_id")]
    id: Option<String>,
    #[serde(default)]
    run_id: Option<String>,
    #[serde(default, alias = "client")]
    agent: Option<String>,
    host: String,
    #[serde(default)]
    cwd: Option<String>,
    summary: String,
    #[serde(default)]
    suggested_command: Option<String>,
    #[serde(default)]
    created_at: Option<String>,
}

fn parse_handoff_message(
    value: &serde_json::Value,
    default_run_id: &str,
) -> Result<HandoffRequest, serde_json::Error> {
    let payload = value.get("handoff").unwrap_or(value);
    let raw: RawHandoff = serde_json::from_value(payload.clone())?;
    let non_empty =
        |opt: Option<String>| opt.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    Ok(HandoffRequest {
        id: non_empty(raw.id).unwrap_or_else(|| Uuid::new_v4().to_string()),
        run_id: non_empty(raw.run_id).unwrap_or_else(|| default_run_id.to_string()),
        agent: non_empty(raw.agent).unwrap_or_default(),
        host: raw.host.trim().to_string(),
        cwd: non_empty(raw.cwd),
        summary: raw.summary.trim().to_string(),
        suggested_command: non_empty(raw.suggested_command),
        created_at: non_empty(raw.created_at).unwrap_or_else(|| chrono::Utc::now().to_rfc3339()),
    })
}

/// Speaks the protocol on one connection until it closes.
async fn session(hub: Arc<AiHub>, stream: UnixStream) {
    let (read, mut write) = stream.into_split();
    let (tx, mut rx) = unbounded_channel::<ClientMsg>();
    let writer = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            let Some(line) = encode(&msg) else { continue };
            if write.write_all(&line).await.is_err() || write.flush().await.is_err() {
                break;
            }
        }
    });

    let _ = tx.send(ClientMsg::Hello {
        version: IPC_VERSION,
        client: CLIENT_NAME.to_string(),
    });
    let _ = tx.send(ClientMsg::Subscribe);
    let _ = tx.send(ClientMsg::ListPending);

    let mut reader = BufReader::new(read);
    let mut attached: Option<(String, u64)> = None;
    loop {
        let line = match read_bounded_line(&mut reader, MAX_IPC_LINE_BYTES).await {
            Ok(BoundedLine::Line(line)) => line,
            Ok(BoundedLine::Eof) => break,
            Ok(BoundedLine::TooLong) => {
                tracing::warn!(
                    max_bytes = MAX_IPC_LINE_BYTES,
                    "closing ai socket: IPC line exceeded maximum length"
                );
                break;
            }
            Err(e) => {
                tracing::debug!("ai socket read failed: {e}");
                break;
            }
        };
        let raw_val = match serde_json::from_str::<serde_json::Value>(&line) {
            Ok(val) => val,
            Err(e) => {
                tracing::warn!("ignoring unreadable ai socket message: {e}");
                continue;
            }
        };
        if raw_val.get("type").and_then(serde_json::Value::as_str) == Some("handoff") {
            let Some((run_id, _)) = &attached else {
                tracing::debug!("ai handoff message before Hello ignored");
                continue;
            };
            match parse_handoff_message(&raw_val, run_id) {
                Ok(handoff) if !handoff.host.is_empty() => hub.on_handoff(handoff),
                Ok(_) => tracing::warn!("ignoring ai handoff message with empty host"),
                Err(e) => tracing::warn!("ignoring malformed ai handoff message: {e}"),
            }
            continue;
        }
        let msg = match serde_json::from_value::<ServerMsg>(raw_val) {
            Ok(msg) => msg,
            Err(e) => {
                // A newer server may send variants this build doesn't know.
                tracing::warn!("ignoring unreadable ai socket message: {e}");
                continue;
            }
        };
        match (&attached, msg) {
            (
                None,
                ServerMsg::Hello {
                    version,
                    run_id,
                    client,
                    policy,
                    started_at,
                    ..
                },
            ) => {
                if version != IPC_VERSION {
                    tracing::warn!(version, "ai run speaks another protocol version");
                    hub.apply(|_, fx| {
                            fx.errors.push((
                                run_id.clone(),
                                format!(
                                    "Run {run_id} uses protocol version {version}; this app uses {IPC_VERSION}. Update bssh."
                                ),
                            ));
                        });
                    break;
                }
                let conn_id = hub.attach(
                    RunHello {
                        run_id: run_id.clone(),
                        client,
                        policy,
                        started_at,
                    },
                    tx.clone(),
                );
                attached = Some((run_id, conn_id));
            }
            (Some((run_id, _)), msg) => {
                if let ServerMsg::Event {
                    event:
                        bayesian_ssh::services::ai::types::AiEvent::Call {
                            call,
                            decision: bayesian_ssh::services::ai::types::Decision::Allow { .. },
                        },
                } = &msg
                    && call.tool == bayesian_ssh::services::ai::types::ToolName::HandoffSession
                    && let Ok(handoff) = parse_handoff_message(&call.args, run_id)
                    && !handoff.host.is_empty()
                {
                    hub.on_handoff(handoff);
                }
                hub.on_message(run_id, msg);
            }
            (None, _) => tracing::debug!("ai socket message before Hello ignored"),
        }
    }
    if let Some((run_id, conn_id)) = attached {
        hub.detach(&run_id, conn_id);
    }
    writer.abort();
}

/// `<ai_dir>/runs` of the active environment. The config is only reloaded
/// when the environment changes.
#[derive(Default)]
struct RunsDirResolver {
    env: Option<String>,
    dir: Option<PathBuf>,
}

impl RunsDirResolver {
    async fn resolve(&mut self) -> Option<PathBuf> {
        let prev_env = self.env.clone();
        let has_dir = self.dir.is_some();
        let resolved = tokio::task::spawn_blocking(move || {
            let env = AppConfig::active_env();
            if prev_env.as_deref() != Some(env.as_str()) || !has_dir {
                let dir = AppConfig::load(None).ok().map(|config| {
                    bayesian_ssh::services::ai::control_client::runs_dir(&ai_dir(&config))
                });
                Some((env, dir))
            } else {
                None
            }
        })
        .await
        .ok()
        .flatten();

        if let Some((env, dir)) = resolved {
            self.env = Some(env);
            self.dir = dir;
        }
        self.dir.clone()
    }
}

/// Lists the runs directory forever, connecting to new sockets.
///
/// Gateway / `bssh ai serve` runs appear here only when they already bind a
/// local `<ai_dir>/runs/<run_id>.sock`. Approvals for gateway agents stay on
/// `bssh teams agent pending`; this loop does not invent a relay protocol.
pub async fn discovery_loop(hub: Arc<AiHub>) {
    let mut resolver = RunsDirResolver::default();
    let mut discovery = Discovery::default();
    let mut last_dir: Option<PathBuf> = None;
    loop {
        if let Some(dir) = resolver.resolve().await {
            if last_dir.as_ref() != Some(&dir) {
                discovery.reset();
                hub.clear_runs();
                last_dir = Some(dir.clone());
            }
            discovery.scan(&hub, &dir).await;
            wait_for_runs_activity(&dir).await;
        } else {
            tokio::time::sleep(SCAN_INTERVAL).await;
        }
    }
}

/// Wake as soon as a socket appears or disappears, otherwise poll quickly.
async fn wait_for_runs_activity(dir: &Path) {
    #[cfg(target_os = "linux")]
    if wait_inotify(dir, SCAN_INTERVAL).await {
        return;
    }
    tokio::time::sleep(SCAN_INTERVAL).await;
}

#[cfg(target_os = "linux")]
async fn wait_inotify(dir: &Path, timeout: Duration) -> bool {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    use tokio::io::Interest;
    use tokio::io::unix::AsyncFd;

    let Ok(c_path) = CString::new(dir.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: inotify_init1 has no preconditions; the fd is owned immediately.
    let raw = unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) };
    if raw < 0 {
        return false;
    }
    // SAFETY: `raw` is a valid fd returned by `inotify_init1` above and is not used again.
    let owned = unsafe { OwnedFd::from_raw_fd(raw) };
    let mask = libc::IN_CREATE
        | libc::IN_DELETE
        | libc::IN_MOVED_TO
        | libc::IN_MOVED_FROM
        | libc::IN_ATTRIB
        | libc::IN_CLOSE_WRITE;
    // SAFETY: `c_path` is a valid NUL-terminated path for this call.
    let wd = unsafe { libc::inotify_add_watch(owned.as_raw_fd(), c_path.as_ptr(), mask) };
    if wd < 0 {
        return false;
    }
    // SAFETY: `owned` is a live inotify fd that stays open for the lifetime of `async_fd`.
    let Ok(async_fd) = (unsafe { AsyncFd::register_with_interest(owned, Interest::READABLE) })
    else {
        return false;
    };
    let ready = tokio::time::timeout(timeout, async_fd.readable()).await;
    match ready {
        Ok(Ok(mut guard)) => {
            let mut buf = [0u8; 1024];
            loop {
                // SAFETY: reading the inotify fd into a local buffer is the documented API.
                let n = unsafe {
                    libc::read(
                        async_fd.get_ref().as_raw_fd(),
                        buf.as_mut_ptr().cast(),
                        buf.len(),
                    )
                };
                if n <= 0 {
                    break;
                }
            }
            guard.clear_ready();
            true
        }
        _ => true,
    }
}
