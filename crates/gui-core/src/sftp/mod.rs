//! Async remote SFTP browser & streaming transfer queue for `bssh-gui-core`.
//!
//! Connects via `bayesian_ssh::services::transport::execute_with_fallback`
//! (`RusshSftpSession` / `SftpSession`) and falls back to
//! `bayesian_ssh::services::sftp_shared` / `TransferService` for bastion,
//! Kerberos, or subprocess-only SSH hosts.

mod ops;
#[cfg(test)]
mod tests;
mod transfers;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use bayesian_ssh::config::AppConfig;
use bayesian_ssh::models::Connection;
use bayesian_ssh::services::transport::SftpSession;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::events::{CoreEvent, EventBus, ToastLevel};
use crate::runtime::shared_runtime;
pub use ops::{format_unix_mode, join_remote_path, parent_remote_path};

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

pub(super) struct SftpInner {
    pub(super) bus: EventBus,
    pub(super) revision: Arc<AtomicU64>,
    pub(super) generation: u64,
    pub(super) connected_host_id: Option<Uuid>,
    pub(super) connected_label: Option<String>,
    pub(super) cwd: String,
    pub(super) entries: Arc<Vec<RemoteSftpEntry>>,
    pub(super) loading: bool,
    pub(super) last_error: Option<String>,
    pub(super) transfers: Vec<TransferJob>,
    pub(super) connection: Option<Connection>,
    pub(super) config: Arc<AppConfig>,
    pub(super) session: Option<Arc<dyn SftpSession>>,
}

impl SftpInner {
    pub(super) fn bump(&mut self) {
        self.revision.fetch_add(1, Ordering::Release);
    }

    pub(super) fn update_transfer(&mut self, id: Uuid, f: impl FnOnce(&mut TransferJob)) {
        if let Some(job) = self.transfers.iter_mut().find(|j| j.id == id) {
            f(job);
            self.bump();
        }
    }

    pub(super) fn update_transfer_silent(&mut self, id: Uuid, f: impl FnOnce(&mut TransferJob)) {
        if let Some(job) = self.transfers.iter_mut().find(|j| j.id == id) {
            f(job);
        }
    }
}

#[derive(Clone)]
pub struct RemoteSftpState {
    pub(super) inner: Arc<Mutex<SftpInner>>,
    revision: Arc<AtomicU64>,
}

impl RemoteSftpState {
    pub fn new(bus: EventBus) -> Self {
        let revision = Arc::new(AtomicU64::new(0));
        Self {
            inner: Arc::new(Mutex::new(SftpInner {
                bus,
                revision: Arc::clone(&revision),
                generation: 0,
                connected_host_id: None,
                connected_label: None,
                cwd: String::new(),
                entries: Arc::new(Vec::new()),
                loading: false,
                last_error: None,
                transfers: Vec::new(),
                connection: None,
                config: Arc::new(AppConfig::default()),
                session: None,
            })),
            revision,
        }
    }

    pub fn snapshot(&self) -> RemoteSftpSnapshot {
        let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        RemoteSftpSnapshot {
            connected_host_id: guard.connected_host_id,
            connected_label: guard.connected_label.clone(),
            cwd: guard.cwd.clone(),
            entries: (*guard.entries).clone(),
            loading: guard.loading,
            last_error: guard.last_error.clone(),
            transfers: guard.transfers.clone(),
        }
    }

    /// Returns shared read-only directory entries (`O(1)` `Arc::clone`, zero entry clones).
    pub fn entries_shared(&self) -> Arc<Vec<RemoteSftpEntry>> {
        let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        Arc::clone(&guard.entries)
    }

    /// Returns `true` while a directory listing or any upload/download transfer is active,
    /// without cloning `RemoteSftpSnapshot`.
    pub fn is_active(&self) -> bool {
        let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        guard.loading
            || guard
                .transfers
                .iter()
                .any(|t| matches!(t.status, TransferStatus::Pending | TransferStatus::Running))
    }

    /// Lock-free monotonic revision counter bumped on directory/status/throttled transfer updates.
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub fn connect(&self, conn: Connection) {
        let label = format!("{}@{}", conn.user, conn.host);
        let (generation, bus) = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            guard.generation = guard.generation.wrapping_add(1);
            guard.connection = Some(conn.clone());
            guard.session = None;
            guard.connected_host_id = Some(conn.id);
            guard.connected_label = Some(label.clone());
            guard.cwd = "~".to_string();
            guard.entries = Arc::new(Vec::new());
            guard.loading = true;
            guard.last_error = None;
            guard.bump();
            (guard.generation, guard.bus.clone())
        };

        let inner = Arc::clone(&self.inner);
        shared_runtime().spawn(async move {
            let cfg = Arc::new(
                tokio::task::spawn_blocking(|| AppConfig::load(None).unwrap_or_default())
                    .await
                    .unwrap_or_default(),
            );
            let native_session = ops::open_native_sftp(&conn, &cfg).await.ok();
            let initial_path = if native_session.is_some() { "~" } else { "." };

            let list_result =
                ops::list_entries_with_fallback(native_session.as_ref(), &cfg, &conn, initial_path)
                    .await;

            let mut guard = inner.lock().unwrap_or_else(|p| p.into_inner());
            if guard.generation != generation {
                return;
            }
            guard.config = cfg;
            guard.loading = false;
            match list_result {
                Ok(entries) => {
                    guard.session = native_session;
                    guard.cwd = initial_path.to_string();
                    guard.entries = Arc::new(entries);
                    guard.last_error = None;
                    guard.bump();
                    drop(guard);
                    bus.emit(CoreEvent::Toast {
                        level: ToastLevel::Success,
                        message: format!("Connected SFTP to {label}"),
                    });
                }
                Err(err) => {
                    let msg = format!("SFTP connect failed ({label}): {err}");
                    guard.last_error = Some(msg.clone());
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
        guard.connected_host_id = None;
        guard.connected_label = None;
        guard.cwd.clear();
        guard.entries = Arc::new(Vec::new());
        guard.loading = false;
        guard.last_error = None;
        guard.bump();
    }

    pub fn list_dir(&self, path: impl Into<String>) {
        let raw_path = path.into();
        let target = if raw_path.trim().is_empty() {
            ".".to_string()
        } else {
            raw_path
        };

        let (generation, conn, cfg, session, bus) = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let Some(conn) = guard.connection.clone() else {
                guard.last_error = Some("Not connected to a remote host".to_string());
                guard.bump();
                return;
            };
            guard.loading = true;
            guard.last_error = None;
            guard.bump();
            (
                guard.generation,
                conn,
                Arc::clone(&guard.config),
                guard.session.clone(),
                guard.bus.clone(),
            )
        };

        let inner = Arc::clone(&self.inner);
        shared_runtime().spawn(async move {
            let result =
                ops::list_entries_with_fallback(session.as_ref(), &cfg, &conn, &target).await;

            let mut guard = inner.lock().unwrap_or_else(|p| p.into_inner());
            if guard.generation != generation {
                return;
            }
            guard.loading = false;
            match result {
                Ok(entries) => {
                    guard.cwd = target;
                    guard.entries = Arc::new(entries);
                    guard.last_error = None;
                    guard.bump();
                }
                Err(err) => {
                    let msg = format!("SFTP list failed: {err}");
                    guard.last_error = Some(msg.clone());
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
            guard.cwd.clone()
        };
        self.list_dir(parent_remote_path(&current));
    }

    pub fn refresh(&self) {
        let current = {
            let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if guard.connection.is_none() {
                return;
            }
            if guard.cwd.is_empty() {
                ".".to_string()
            } else {
                guard.cwd.clone()
            }
        };
        self.list_dir(current);
    }

    pub fn mkdir(&self, name: String) {
        let (conn, cfg, session, bus, target) = {
            let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let Some(conn) = guard.connection.clone() else {
                return;
            };
            let base = if guard.cwd.is_empty() {
                "."
            } else {
                &guard.cwd
            };
            let target = join_remote_path(base, name.trim());
            (
                conn,
                Arc::clone(&guard.config),
                guard.session.clone(),
                guard.bus.clone(),
                target,
            )
        };

        let state = self.clone();
        shared_runtime().spawn(async move {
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
        let (conn, cfg, session, bus, is_dir) = {
            let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let Some(conn) = guard.connection.clone() else {
                return;
            };
            let is_dir = guard
                .entries
                .iter()
                .find(|e| e.path == remote_path)
                .is_some_and(|e| e.is_dir);
            (
                conn,
                Arc::clone(&guard.config),
                guard.session.clone(),
                guard.bus.clone(),
                is_dir,
            )
        };

        let state = self.clone();
        shared_runtime().spawn(async move {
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

        let (conn, cfg, session, bus) = {
            let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let Some(conn) = guard.connection.clone() else {
                return;
            };
            (
                conn,
                Arc::clone(&guard.config),
                guard.session.clone(),
                guard.bus.clone(),
            )
        };

        let state = self.clone();
        shared_runtime().spawn(async move {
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
