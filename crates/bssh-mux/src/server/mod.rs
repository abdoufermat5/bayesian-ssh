//! Unix domain socket daemon managing persistent PTY sessions for `bssh-mux`.
//!
//! Sessions survive client disconnects and keep streaming PTY output into their
//! bounded [`ScrollbackRing`](crate::ring::ScrollbackRing) until explicitly killed or the child shell exits.

mod handler;
mod session;

use crate::protocol::generate_secret_token;
use crate::ring::DEFAULT_RING_CAPACITY_BYTES;
use anyhow::{Context, Result, bail};
use handler::handle_connection;
use session::SessionHandle;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::RwLock;
use tracing::{debug, info, warn};
use uuid::Uuid;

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
        // Keep the background daemon alive when a detached SSH PTY sends SIGHUP.
        #[cfg(unix)]
        let mut sighup =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup()).ok();

        loop {
            #[cfg(unix)]
            let sighup_fut = async {
                if let Some(sig) = sighup.as_mut() {
                    let _ = sig.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            };
            #[cfg(not(unix))]
            let sighup_fut = std::future::pending::<()>();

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
                _ = sighup_fut => {
                    debug!("ignoring SIGHUP in bssh-mux daemon");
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
