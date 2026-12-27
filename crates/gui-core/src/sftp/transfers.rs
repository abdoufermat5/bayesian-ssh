//! Upload & download transfer queue methods for [`super::RemoteSftpState`].

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::{Result, anyhow};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::services::sftp_shared;
use uuid::Uuid;

use super::{
    RemoteSftpState, SftpInner, TransferDirection, TransferJob, TransferStatus, join_remote_path,
    ops, sftp_runtime,
};
use crate::events::{CoreEvent, EventBus, ToastLevel};

impl RemoteSftpState {
    pub fn upload_file(&self, local: PathBuf, remote_dir: Option<String>) {
        let file_name = local
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "upload".to_string());
        let bytes_total = std::fs::metadata(&local).map(|m| m.len()).unwrap_or(0);

        let (conn, session, bus, job_id, remote_path) = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let Some(conn) = guard.connection.clone() else {
                let bus = guard.bus.clone();
                drop(guard);
                bus.emit(CoreEvent::Toast {
                    level: ToastLevel::Error,
                    message: "Connect to a remote host before uploading".to_string(),
                });
                return;
            };
            let base = remote_dir
                .filter(|d| !d.trim().is_empty())
                .unwrap_or_else(|| {
                    if guard.snapshot.cwd.is_empty() {
                        ".".to_string()
                    } else {
                        guard.snapshot.cwd.clone()
                    }
                });
            let remote_path = join_remote_path(&base, &file_name);
            let job_id = Uuid::new_v4();
            guard.snapshot.transfers.push(TransferJob {
                id: job_id,
                direction: TransferDirection::Upload,
                local_path: local.clone(),
                remote_path: remote_path.clone(),
                file_name: file_name.clone(),
                bytes_done: 0,
                bytes_total,
                status: TransferStatus::Pending,
            });
            guard.bump();
            (
                conn,
                guard.session.clone(),
                guard.bus.clone(),
                job_id,
                remote_path,
            )
        };

        let state = self.clone();
        sftp_runtime().spawn(async move {
            state
                .inner
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .update_transfer(job_id, |j| j.status = TransferStatus::Running);

            let cfg = AppConfig::load(None).unwrap_or_default();
            let result = if let Some(sftp) = session {
                ops::stream_upload_native(
                    sftp,
                    &local,
                    &remote_path,
                    Arc::clone(&state.inner),
                    job_id,
                )
                .await
            } else {
                ops::upload_fallback(
                    &cfg,
                    &conn,
                    &local,
                    &remote_path,
                    Arc::clone(&state.inner),
                    job_id,
                )
                .await
            };

            let ok = finish_transfer(&state.inner, &bus, job_id, "Upload", &file_name, result);
            if ok {
                state.refresh();
            }
        });
    }

    pub fn download_file(&self, remote_path: String, local_dir: PathBuf) {
        let file_name = remote_path
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("download")
            .to_string();
        let local_path = local_dir.join(&file_name);

        let (conn, session, bus, job_id) = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let Some(conn) = guard.connection.clone() else {
                let bus = guard.bus.clone();
                drop(guard);
                bus.emit(CoreEvent::Toast {
                    level: ToastLevel::Error,
                    message: "Connect to a remote host before downloading".to_string(),
                });
                return;
            };
            let known_size = guard
                .snapshot
                .entries
                .iter()
                .find(|e| e.path == remote_path)
                .map_or(0, |e| e.size);
            let job_id = Uuid::new_v4();
            guard.snapshot.transfers.push(TransferJob {
                id: job_id,
                direction: TransferDirection::Download,
                local_path: local_path.clone(),
                remote_path: remote_path.clone(),
                file_name: file_name.clone(),
                bytes_done: 0,
                bytes_total: known_size,
                status: TransferStatus::Pending,
            });
            guard.bump();
            (conn, guard.session.clone(), guard.bus.clone(), job_id)
        };

        let inner = Arc::clone(&self.inner);
        sftp_runtime().spawn(async move {
            inner
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .update_transfer(job_id, |j| j.status = TransferStatus::Running);

            let cfg = AppConfig::load(None).unwrap_or_default();
            let result = if let Some(sftp) = session {
                ops::stream_download_native(
                    sftp,
                    &remote_path,
                    &local_path,
                    Arc::clone(&inner),
                    job_id,
                )
                .await
            } else {
                sftp_shared::download_remote_file(&cfg, &conn.name, &remote_path, &local_path)
                    .await
                    .map_err(|e| anyhow!(e))
            };

            let _ = finish_transfer(&inner, &bus, job_id, "Download", &file_name, result);
        });
    }

    pub fn clear_completed_transfers(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let before = guard.snapshot.transfers.len();
        guard
            .snapshot
            .transfers
            .retain(|j| matches!(j.status, TransferStatus::Pending | TransferStatus::Running));
        if guard.snapshot.transfers.len() != before {
            guard.bump();
        }
    }
}

fn finish_transfer(
    inner: &Arc<Mutex<SftpInner>>,
    bus: &EventBus,
    job_id: Uuid,
    verb: &str,
    file_name: &str,
    result: Result<u64>,
) -> bool {
    match result {
        Ok(written) => {
            inner
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .update_transfer(job_id, |j| {
                    j.bytes_done = written.max(j.bytes_done);
                    if j.bytes_total == 0 {
                        j.bytes_total = j.bytes_done;
                    }
                    j.status = TransferStatus::Completed;
                });
            bus.emit(CoreEvent::Toast {
                level: ToastLevel::Success,
                message: format!("{verb}ed {file_name}"),
            });
            true
        }
        Err(err) => {
            let msg = err.to_string();
            inner
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .update_transfer(job_id, |j| j.status = TransferStatus::Failed(msg.clone()));
            bus.emit(CoreEvent::Toast {
                level: ToastLevel::Error,
                message: format!("{verb} failed ({file_name}): {msg}"),
            });
            false
        }
    }
}
