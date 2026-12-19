//! Client side of the local control socket (protocol in `ipc.rs`).
//!
//! Used by `bssh ai approve | stop | status` and by the desktop app.
//! Each running `bssh ai mcp` serves `<ai_dir>/runs/<run_id>.sock`; [`connect_all`] connects
//! to every live one and removes sockets whose process is gone.

use super::ipc::{ClientMsg, IPC_VERSION, ServerMsg};
use super::types::{ApprovalOutcome, ApprovalRequest, Grant};
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What the server said about its run in `ServerMsg::Hello`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RunHello {
    pub run_id: String,
    pub client: String,
    pub policy: String,
    pub started_at: String,
    /// Empty when the server predates it. Left out of `bssh ai status --json`, which keeps
    /// its shape.
    #[serde(skip_serializing)]
    pub on_behalf_of: String,
    #[serde(skip_serializing)]
    pub hosts: Vec<String>,
}

/// Longest socket path we create: `sun_path` is 108 bytes on Linux (104 on macOS), NUL included.
const MAX_SOCKET_PATH: usize = 100;
/// `/<run_id>.sock` with a v4 UUID.
const SOCKET_NAME_LEN: usize = 1 + 36 + ".sock".len();

/// Directory holding the per-run sockets: `<ai_dir>/runs`, unless socket paths there would be
/// too long for a Unix socket (deep homes, long environment names). Then a short per-user
/// directory, `$XDG_RUNTIME_DIR/bssh-ai/<hash of ai_dir>` (or `<tmp>/bssh-ai-<user>/<hash>`).
/// The choice depends only on `ai_dir`, so servers and clients always agree.
pub fn runs_dir(ai_dir: &Path) -> PathBuf {
    let default = ai_dir.join("runs");
    if default.as_os_str().len() + SOCKET_NAME_LEN <= MAX_SOCKET_PATH {
        return default;
    }
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(ai_dir.as_os_str().as_encoded_bytes());
    let tag: String = digest[..6].iter().map(|b| format!("{b:02x}")).collect();
    let base = match std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        Some(rt) => PathBuf::from(rt).join("bssh-ai"),
        None => std::env::temp_dir().join(format!("bssh-ai-{}", whoami::username())),
    };
    base.join(tag)
}

/// Create `runs_dir(ai_dir)` with mode 0700. For the short path outside `ai_dir`, its parent
/// too, and both must be real directories owned by the same user as `ai_dir`'s parent: the
/// sockets inside accept approvals.
pub fn ensure_runs_dir(ai_dir: &Path) -> Result<PathBuf> {
    let dir = runs_dir(ai_dir);
    std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let owner = std::fs::metadata(ai_dir.parent().unwrap_or(ai_dir))
            .map(|m| m.uid())
            .ok();
        let mut dirs = vec![dir.clone()];
        if !dir.starts_with(ai_dir) {
            dirs.extend(dir.parent().map(Path::to_path_buf));
        }
        for d in dirs {
            let meta = std::fs::symlink_metadata(&d)?;
            if !meta.is_dir() || owner.is_some_and(|uid| meta.uid() != uid) {
                bail!("{} is not a directory owned by you", d.display());
            }
            std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(dir)
}

/// Socket path for a run.
pub fn socket_path(ai_dir: &Path, run_id: &str) -> PathBuf {
    runs_dir(ai_dir).join(format!("{run_id}.sock"))
}

/// Every `<ai_dir>/runs/*.sock`, sorted. Missing directory = no runs.
pub fn list_sockets(ai_dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = match std::fs::read_dir(runs_dir(ai_dir)) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "sock"))
            .collect(),
        Err(_) => Vec::new(),
    };
    out.sort();
    out
}

#[cfg(unix)]
pub use unix_impl::*;

#[cfg(unix)]
mod unix_impl {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixStream;
    use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

    /// One connection to a run's control socket.
    pub struct ControlClient {
        pub hello: RunHello,
        pub socket: PathBuf,
        reader: tokio::io::Lines<BufReader<OwnedReadHalf>>,
        writer: OwnedWriteHalf,
    }

    const IO_TIMEOUT: Duration = Duration::from_secs(10);

    impl ControlClient {
        /// Connect and do the Hello exchange. `name` identifies this client
        /// (`bssh-cli`, `bssh-desktop`).
        pub async fn connect(socket: &Path, name: &str) -> Result<Self> {
            let stream = tokio::time::timeout(IO_TIMEOUT, UnixStream::connect(socket))
                .await
                .map_err(|_| anyhow::anyhow!("timed out connecting to {}", socket.display()))?
                .with_context(|| format!("connect {}", socket.display()))?;
            let (rd, writer) = stream.into_split();
            let mut me = Self {
                hello: RunHello {
                    run_id: String::new(),
                    client: String::new(),
                    policy: String::new(),
                    started_at: String::new(),
                    on_behalf_of: String::new(),
                    hosts: Vec::new(),
                },
                socket: socket.to_path_buf(),
                reader: BufReader::new(rd).lines(),
                writer,
            };
            me.send(&ClientMsg::Hello {
                version: IPC_VERSION,
                client: name.to_string(),
            })
            .await?;
            match me.recv().await? {
                ServerMsg::Hello {
                    run_id,
                    client,
                    policy,
                    started_at,
                    on_behalf_of,
                    hosts,
                    ..
                } => {
                    me.hello = RunHello {
                        run_id,
                        client,
                        policy,
                        started_at,
                        on_behalf_of,
                        hosts,
                    };
                    Ok(me)
                }
                ServerMsg::Error { message } => bail!("{message}"),
                other => bail!("unexpected reply to hello: {other:?}"),
            }
        }

        pub async fn send(&mut self, msg: &ClientMsg) -> Result<()> {
            let mut line = serde_json::to_vec(msg)?;
            line.push(b'\n');
            tokio::time::timeout(IO_TIMEOUT, self.writer.write_all(&line))
                .await
                .map_err(|_| anyhow::anyhow!("timed out writing to the control socket"))??;
            Ok(())
        }

        /// Next message from the server (any kind). Errors when the server closes.
        pub async fn recv(&mut self) -> Result<ServerMsg> {
            match self.reader.next_line().await? {
                Some(l) => {
                    Ok(serde_json::from_str(&l).with_context(|| format!("bad message: {l}"))?)
                }
                None => bail!("the run closed the control socket"),
            }
        }

        /// Like [`recv`](Self::recv) with a timeout; `Ok(None)` on timeout.
        pub async fn recv_timeout(&mut self, wait: Duration) -> Result<Option<ServerMsg>> {
            match tokio::time::timeout(wait, self.recv()).await {
                Ok(r) => r.map(Some),
                Err(_) => Ok(None),
            }
        }

        /// Send a request and wait for its answer, skipping pushed messages
        /// (`NewRequest`, `Event`) that arrive in between.
        pub async fn request(&mut self, msg: &ClientMsg) -> Result<ServerMsg> {
            self.send(msg).await?;
            loop {
                let reply = tokio::time::timeout(IO_TIMEOUT, self.recv())
                    .await
                    .map_err(|_| anyhow::anyhow!("timed out waiting for the run to answer"))??;
                match reply {
                    ServerMsg::NewRequest { .. } | ServerMsg::Event { .. } => continue,
                    other => return Ok(other),
                }
            }
        }

        async fn expect_ok(&mut self, msg: &ClientMsg) -> Result<()> {
            match self.request(msg).await? {
                ServerMsg::Ok => Ok(()),
                ServerMsg::Error { message } => bail!("{message}"),
                other => bail!("unexpected reply: {other:?}"),
            }
        }

        pub async fn pending(&mut self) -> Result<Vec<ApprovalRequest>> {
            match self.request(&ClientMsg::ListPending).await? {
                ServerMsg::Pending { requests } => Ok(requests),
                ServerMsg::Error { message } => bail!("{message}"),
                other => bail!("unexpected reply: {other:?}"),
            }
        }

        pub async fn grants(&mut self) -> Result<Vec<Grant>> {
            match self.request(&ClientMsg::ListGrants).await? {
                ServerMsg::Grants { grants } => Ok(grants),
                ServerMsg::Error { message } => bail!("{message}"),
                other => bail!("unexpected reply: {other:?}"),
            }
        }

        pub async fn decide(&mut self, request_id: &str, outcome: ApprovalOutcome) -> Result<()> {
            self.expect_ok(&ClientMsg::Decide {
                request_id: request_id.to_string(),
                outcome,
            })
            .await
        }

        pub async fn revoke_grant(&mut self, grant_id: &str) -> Result<()> {
            self.expect_ok(&ClientMsg::RevokeGrant {
                grant_id: grant_id.to_string(),
            })
            .await
        }

        pub async fn resume(&mut self, by: &str) -> Result<()> {
            self.expect_ok(&ClientMsg::Resume { by: by.to_string() })
                .await
        }

        pub async fn stop(&mut self, reason: &str) -> Result<()> {
            self.expect_ok(&ClientMsg::Stop {
                reason: reason.to_string(),
            })
            .await
        }

        /// Start receiving events; read them with [`recv`](Self::recv).
        pub async fn subscribe(&mut self) -> Result<()> {
            self.expect_ok(&ClientMsg::Subscribe).await
        }
    }

    /// Connect to every live run socket under `ai_dir`. A socket nobody listens on
    /// (`ConnectionRefused`, left by a crashed run) is removed; other failures are skipped
    /// with a debug log.
    pub async fn connect_all(ai_dir: &Path, name: &str) -> Vec<ControlClient> {
        let mut out = Vec::new();
        for sock in list_sockets(ai_dir) {
            match ControlClient::connect(&sock, name).await {
                Ok(c) => out.push(c),
                Err(e) => {
                    let stale = e
                        .chain()
                        .filter_map(|c| c.downcast_ref::<std::io::Error>())
                        .any(|io| {
                            matches!(
                                io.kind(),
                                std::io::ErrorKind::ConnectionRefused
                                    | std::io::ErrorKind::NotFound
                            )
                        });
                    if stale {
                        tracing::debug!("removing stale socket {}", sock.display());
                        let _ = std::fs::remove_file(&sock);
                    } else {
                        tracing::debug!("skipping {}: {e}", sock.display());
                    }
                }
            }
        }
        out
    }
}

/// Placeholder so the CLI compiles on platforms without Unix sockets.
#[cfg(not(unix))]
pub struct ControlClient {
    pub hello: RunHello,
    pub socket: PathBuf,
}

#[cfg(not(unix))]
pub async fn connect_all(_ai_dir: &Path, _name: &str) -> Vec<ControlClient> {
    Vec::new()
}

#[cfg(all(test, unix))]
mod tests;

#[cfg(test)]
mod socket_path_tests;
