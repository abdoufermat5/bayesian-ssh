//! Async remote SFTP browser & streaming transfer queue for `bssh-gui-core`.
//!
//! Connects via `bayesian_ssh::services::transport::execute_with_fallback`
//! (`RusshSftpSession` / `SftpSession`) and falls back to
//! `bayesian_ssh::services::sftp_shared` / `TransferService` for bastion,
//! Kerberos, or subprocess-only SSH hosts.

mod ops;
mod transfers;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use bayesian_ssh::config::AppConfig;
use bayesian_ssh::models::Connection;
use bayesian_ssh::services::transport::SftpSession;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::events::{CoreEvent, EventBus, ToastLevel};
pub use ops::{format_unix_mode, join_remote_path, parent_remote_path};

pub(super) fn sftp_runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("bssh-sftp")
            .build()
            .expect("failed to initialize SFTP tokio runtime")
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteSftpEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub permissions: String,
    pub modified: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransferDirection {
    Upload,
    Download,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransferStatus {
    Pending,
    Running,
    Completed,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferJob {
    pub id: Uuid,
    pub direction: TransferDirection,
    pub local_path: PathBuf,
    pub remote_path: String,
    pub file_name: String,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub status: TransferStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RemoteSftpSnapshot {
    pub connected_host_id: Option<Uuid>,
    pub connected_label: Option<String>,
    pub cwd: String,
    pub entries: Vec<RemoteSftpEntry>,
    pub loading: bool,
    pub last_error: Option<String>,
    pub transfers: Vec<TransferJob>,
}

struct SftpInner {
    bus: EventBus,
    revision: u64,
    generation: u64,
    snapshot: RemoteSftpSnapshot,
    connection: Option<Connection>,
    session: Option<Arc<dyn SftpSession>>,
}

impl SftpInner {
    fn bump(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    fn update_transfer(&mut self, id: Uuid, f: impl FnOnce(&mut TransferJob)) {
        if let Some(job) = self.snapshot.transfers.iter_mut().find(|j| j.id == id) {
            f(job);
            self.bump();
        }
    }
}

#[derive(Clone)]
pub struct RemoteSftpState {
    inner: Arc<Mutex<SftpInner>>,
}

impl RemoteSftpState {
    pub fn new(bus: EventBus) -> Self {
        Self {
            inner: Arc::new(Mutex::new(SftpInner {
                bus,
                revision: 0,
                generation: 0,
                snapshot: RemoteSftpSnapshot::default(),
                connection: None,
                session: None,
            })),
        }
    }

    pub fn snapshot(&self) -> RemoteSftpSnapshot {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .snapshot
            .clone()
    }

    pub fn revision(&self) -> u64 {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .revision
    }

    pub fn connect(&self, conn: Connection) {
        let label = format!("{}@{}", conn.user, conn.host);
        let (generation, bus) = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            guard.generation = guard.generation.wrapping_add(1);
            guard.connection = Some(conn.clone());
            guard.session = None;
            guard.snapshot.connected_host_id = Some(conn.id);
            guard.snapshot.connected_label = Some(label.clone());
            guard.snapshot.cwd = "~".to_string();
            guard.snapshot.entries.clear();
            guard.snapshot.loading = true;
            guard.snapshot.last_error = None;
            guard.bump();
            (guard.generation, guard.bus.clone())
        };

        let inner = Arc::clone(&self.inner);
        sftp_runtime().spawn(async move {
            let cfg = AppConfig::load(None).unwrap_or_default();
            let native_session = ops::open_native_sftp(&conn, &cfg).await.ok();
            let initial_path = if native_session.is_some() { "~" } else { "." };

            let list_result =
                ops::list_entries_with_fallback(native_session.as_ref(), &cfg, &conn, initial_path)
                    .await;

            let mut guard = inner.lock().unwrap_or_else(|p| p.into_inner());
            if guard.generation != generation {
                return;
            }
            guard.snapshot.loading = false;
            match list_result {
                Ok(entries) => {
                    guard.session = native_session;
                    guard.snapshot.cwd = initial_path.to_string();
                    guard.snapshot.entries = entries;
                    guard.snapshot.last_error = None;
                    guard.bump();
                    drop(guard);
                    bus.emit(CoreEvent::Toast {
                        level: ToastLevel::Success,
                        message: format!("Connected SFTP to {label}"),
                    });
                }
                Err(err) => {
                    let msg = format!("SFTP connect failed ({label}): {err}");
                    guard.snapshot.last_error = Some(msg.clone());
                    guard.bump();
                    drop(guard);
                    bus.emit(CoreEvent::Toast {
                        level: ToastLevel::Error,
                        message: msg,
                    });
                }
            }
        });
    }

    pub fn disconnect(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        guard.generation = guard.generation.wrapping_add(1);
        guard.connection = None;
        guard.session = None;
        guard.snapshot.connected_host_id = None;
        guard.snapshot.connected_label = None;
        guard.snapshot.cwd.clear();
        guard.snapshot.entries.clear();
        guard.snapshot.loading = false;
        guard.snapshot.last_error = None;
        guard.bump();
    }

    pub fn list_dir(&self, path: impl Into<String>) {
        let raw_path = path.into();
        let target = if raw_path.trim().is_empty() {
            ".".to_string()
        } else {
            raw_path
        };

        let (generation, conn, session, bus) = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let Some(conn) = guard.connection.clone() else {
                guard.snapshot.last_error = Some("Not connected to a remote host".to_string());
                guard.bump();
                return;
            };
            guard.snapshot.loading = true;
            guard.snapshot.last_error = None;
            guard.bump();
            (
                guard.generation,
                conn,
                guard.session.clone(),
                guard.bus.clone(),
            )
        };

        let inner = Arc::clone(&self.inner);
        sftp_runtime().spawn(async move {
            let cfg = AppConfig::load(None).unwrap_or_default();
            let result =
                ops::list_entries_with_fallback(session.as_ref(), &cfg, &conn, &target).await;

            let mut guard = inner.lock().unwrap_or_else(|p| p.into_inner());
            if guard.generation != generation {
                return;
            }
            guard.snapshot.loading = false;
            match result {
                Ok(entries) => {
                    guard.snapshot.cwd = target;
                    guard.snapshot.entries = entries;
                    guard.snapshot.last_error = None;
                    guard.bump();
                }
                Err(err) => {
                    let msg = format!("SFTP list failed: {err}");
                    guard.snapshot.last_error = Some(msg.clone());
                    guard.bump();
                    drop(guard);
                    bus.emit(CoreEvent::Toast {
                        level: ToastLevel::Error,
                        message: msg,
                    });
                }
            }
        });
    }

    pub fn navigate_to(&self, path: impl Into<String>) {
        self.list_dir(path);
    }

    pub fn navigate_up(&self) {
        let current = {
            let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if guard.connection.is_none() {
                return;
            }
            guard.snapshot.cwd.clone()
        };
        self.list_dir(parent_remote_path(&current));
    }

    pub fn refresh(&self) {
        let current = {
            let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if guard.connection.is_none() {
                return;
            }
            if guard.snapshot.cwd.is_empty() {
                ".".to_string()
            } else {
                guard.snapshot.cwd.clone()
            }
        };
        self.list_dir(current);
    }

    pub fn mkdir(&self, name: String) {
        let (conn, session, bus, target) = {
            let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let Some(conn) = guard.connection.clone() else {
                return;
            };
            let base = if guard.snapshot.cwd.is_empty() {
                "."
            } else {
                &guard.snapshot.cwd
            };
            let target = join_remote_path(base, name.trim());
            (conn, guard.session.clone(), guard.bus.clone(), target)
        };

        let state = self.clone();
        sftp_runtime().spawn(async move {
            let cfg = AppConfig::load(None).unwrap_or_default();
            match ops::mkdir_with_fallback(session.as_ref(), &cfg, &conn, &target).await {
                Ok(()) => {
                    bus.emit(CoreEvent::Toast {
                        level: ToastLevel::Success,
                        message: format!("Created directory {target}"),
                    });
                    state.refresh();
                }
                Err(err) => bus.emit(CoreEvent::Toast {
                    level: ToastLevel::Error,
                    message: format!("mkdir failed: {err}"),
                }),
            }
        });
    }

    pub fn delete(&self, remote_path: String) {
        let (conn, session, bus, is_dir) = {
            let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let Some(conn) = guard.connection.clone() else {
                return;
            };
            let is_dir = guard
                .snapshot
                .entries
                .iter()
                .find(|e| e.path == remote_path)
                .is_some_and(|e| e.is_dir);
            (conn, guard.session.clone(), guard.bus.clone(), is_dir)
        };

        let state = self.clone();
        sftp_runtime().spawn(async move {
            let cfg = AppConfig::load(None).unwrap_or_default();
            match ops::delete_with_fallback(session.as_ref(), &cfg, &conn, &remote_path, is_dir)
                .await
            {
                Ok(()) => {
                    bus.emit(CoreEvent::Toast {
                        level: ToastLevel::Success,
                        message: format!("Deleted {remote_path}"),
                    });
                    state.refresh();
                }
                Err(err) => bus.emit(CoreEvent::Toast {
                    level: ToastLevel::Error,
                    message: format!("Delete failed: {err}"),
                }),
            }
        });
    }

    pub fn rename(&self, from: String, to: String) {
        let (valid_from, valid_to) = match ops::validate_rename_paths(&from, &to) {
            Ok(paths) => paths,
            Err(err) => {
                let bus = self
                    .inner
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .bus
                    .clone();
                bus.emit(CoreEvent::Toast {
                    level: ToastLevel::Error,
                    message: format!("Rename failed: {err}"),
                });
                return;
            }
        };
        if valid_from == valid_to {
            return;
        }

        let (conn, session, bus) = {
            let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let Some(conn) = guard.connection.clone() else {
                return;
            };
            (conn, guard.session.clone(), guard.bus.clone())
        };

        let state = self.clone();
        sftp_runtime().spawn(async move {
            let cfg = AppConfig::load(None).unwrap_or_default();
            match ops::rename_with_fallback(session.as_ref(), &cfg, &conn, &valid_from, &valid_to)
                .await
            {
                Ok(()) => {
                    bus.emit(CoreEvent::Toast {
                        level: ToastLevel::Success,
                        message: format!("Renamed {valid_from} -> {valid_to}"),
                    });
                    state.refresh();
                }
                Err(err) => bus.emit(CoreEvent::Toast {
                    level: ToastLevel::Error,
                    message: format!("Rename failed: {err}"),
                }),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_and_normalizes_remote_paths() {
        assert_eq!(join_remote_path("/", "etc"), "/etc");
        assert_eq!(join_remote_path("/var/log/", "syslog"), "/var/log/syslog");
        assert_eq!(join_remote_path("~", "notes.txt"), "~/notes.txt");
        assert_eq!(join_remote_path(".", "file.rs"), "file.rs");
        assert_eq!(parent_remote_path("/var/log/nginx/"), "/var/log");
        assert_eq!(parent_remote_path("/var"), "/");
        assert_eq!(parent_remote_path("/"), "/");
        assert_eq!(parent_remote_path("~/app/src"), "~/app");
        assert_eq!(parent_remote_path("~/app"), "~");
    }

    #[test]
    fn formats_unix_permissions() {
        assert_eq!(format_unix_mode(0o755, true, false), "drwxr-xr-x");
        assert_eq!(format_unix_mode(0o644, false, false), "-rw-r--r--");
        assert_eq!(format_unix_mode(0o777, false, true), "lrwxrwxrwx");
    }

    #[test]
    fn snapshot_transitions_and_transfer_cleanup() {
        let state = RemoteSftpState::new(EventBus::new());
        assert_eq!(state.revision(), 0);
        assert!(state.snapshot().connected_host_id.is_none());

        let completed_id = Uuid::new_v4();
        let running_id = Uuid::new_v4();
        {
            let mut guard = state.inner.lock().unwrap();
            guard.snapshot.transfers.push(TransferJob {
                id: completed_id,
                direction: TransferDirection::Upload,
                local_path: PathBuf::from("/tmp/a.txt"),
                remote_path: "/home/u/a.txt".to_string(),
                file_name: "a.txt".to_string(),
                bytes_done: 100,
                bytes_total: 100,
                status: TransferStatus::Completed,
            });
            guard.snapshot.transfers.push(TransferJob {
                id: running_id,
                direction: TransferDirection::Download,
                local_path: PathBuf::from("/tmp/b.txt"),
                remote_path: "/home/u/b.txt".to_string(),
                file_name: "b.txt".to_string(),
                bytes_done: 40,
                bytes_total: 100,
                status: TransferStatus::Running,
            });
            guard.update_transfer(running_id, |j| j.bytes_done = 75);
        }

        assert_eq!(state.snapshot().transfers[1].bytes_done, 75);
        state.clear_completed_transfers();
        let snap = state.snapshot();
        assert_eq!(snap.transfers.len(), 1);
        assert_eq!(snap.transfers[0].id, running_id);

        state.disconnect();
        assert!(state.snapshot().cwd.is_empty());
    }
}
