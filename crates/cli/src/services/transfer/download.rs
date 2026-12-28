//! Single-file and recursive SFTP download methods for [`TransferService`].

use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};
use tokio::fs;
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use super::{
    BoxFuture, CHANNEL_CAP, PROGRESS_INTERVAL, ProgressFn, TransferService, dir_file_count,
    dir_total_bytes, is_plain_file_name, open_no_follow_create, partial_path, reject_traversal,
};
use crate::models::Connection;

impl TransferService {
    /// Download `remote_path` from `connection` to `local_path`.
    ///
    /// Writes to a sibling temp file and atomically renames into place on
    /// success, so a partial download never clobbers the destination. The
    /// temp file is created exclusively (`O_EXCL`) so a pre-existing
    /// symlink cannot redirect the write.
    pub async fn download(
        &self,
        connection: &Connection,
        remote_path: &str,
        local_path: &Path,
        progress: Option<ProgressFn>,
    ) -> Result<u64> {
        // Reject `..` path components in the remote name (defense in
        // depth — SFTP is a separate trust boundary but the local
        // caller can still be surprised).
        reject_traversal(remote_path).map_err(|e| anyhow::anyhow!("invalid remote path: {e}"))?;

        match self.open_sftp_or_password_fallback(connection).await? {
            Some(sftp) => {
                self.download_on(sftp, connection, remote_path, local_path, progress)
                    .await
            }
            None => {
                self.scp_download(connection, remote_path, local_path, false)
                    .await?;
                let bytes = fs::metadata(local_path).await.map(|m| m.len()).unwrap_or(0);
                if let Some(cb) = progress {
                    cb(bytes, Some(bytes));
                }
                Ok(bytes)
            }
        }
    }

    /// Download over an already-open SFTP session.
    ///
    /// Takes ownership of `sftp` so the reader can be driven concurrently on a
    /// background task while chunks stream to the sibling temp file.
    pub(crate) async fn download_on(
        &self,
        sftp: Box<dyn crate::services::transport::types::SftpSession>,
        connection: &Connection,
        remote_path: &str,
        local_path: &Path,
        progress: Option<ProgressFn>,
    ) -> Result<u64> {
        reject_traversal(remote_path).map_err(|e| anyhow::anyhow!("invalid remote path: {e}"))?;

        info!(
            "download {}:{} → {}",
            connection.host,
            remote_path,
            local_path.display(),
        );

        // Stat the remote file first so we can report total size.
        let remote_size = sftp.stat(remote_path).await.ok().map(|e| e.size);

        let (tx, mut rx) = mpsc::channel::<Vec<u8>>(CHANNEL_CAP);

        // Drive the SFTP read on a background task. If the channel
        // closes (because we error out below), the reader is signalled
        // and aborts — no silent hang on a slow writer.
        let remote_path_owned = remote_path.to_owned();
        let sftp_handle = tokio::spawn(async move { sftp.read_all(&remote_path_owned, tx).await });

        // Atomic write: create a temp file alongside the destination,
        // rename on success.
        let temp_path = partial_path(local_path);

        let mut file = open_no_follow_create(&temp_path).await?;
        let mut bytes_received: u64 = 0;
        let mut last_emit: Option<Instant> = None;
        let mut pending_progress = false;
        while let Some(chunk) = rx.recv().await {
            if let Err(e) = file.write_all(&chunk).await {
                // Best-effort cleanup so we don't leave a half-written
                // file lying around.
                let _ = tokio::fs::remove_file(&temp_path).await;
                return Err(anyhow::Error::from(e).context("write chunk to local file"));
            }
            bytes_received += chunk.len() as u64;
            if let Some(ref cb) = progress {
                let is_final = remote_size.is_some_and(|t| bytes_received >= t);
                let ready = is_final || last_emit.is_none_or(|t| t.elapsed() >= PROGRESS_INTERVAL);
                if ready {
                    cb(bytes_received, remote_size);
                    last_emit = Some(Instant::now());
                    pending_progress = false;
                } else {
                    pending_progress = true;
                }
            }
            debug!("download progress: {bytes_received}");
        }
        if pending_progress && let Some(ref cb) = progress {
            cb(bytes_received, remote_size);
        }

        if let Err(e) = file.flush().await {
            let _ = tokio::fs::remove_file(&temp_path).await;
            return Err(anyhow::Error::from(e).context("flush local file"));
        }
        drop(file);

        let read = match sftp_handle.await {
            Ok(Ok(n)) => n,
            Ok(Err(e)) => {
                let _ = tokio::fs::remove_file(&temp_path).await;
                return Err(anyhow::anyhow!("SFTP read error: {e}"));
            }
            Err(e) => {
                let _ = tokio::fs::remove_file(&temp_path).await;
                return Err(anyhow::Error::from(e).context("SFTP read task panic"));
            }
        };

        // Atomic rename into place.
        if let Err(e) = tokio::fs::rename(&temp_path, local_path).await {
            let _ = tokio::fs::remove_file(&temp_path).await;
            return Err(anyhow::Error::from(e).context("rename temp file into place"));
        }

        info!(
            "download complete: {read} bytes saved to {}",
            local_path.display()
        );
        Ok(read)
    }

    // ──────────────────────────────────────────────────────────────────────
    // Recursive upload: local directory → remote directory
    // ──────────────────────────────────────────────────────────────────────

    /// Recursively download a remote directory to a local path.
    ///
    /// Returns `(files_transferred, total_bytes)`.
    pub async fn download_recursive(
        &self,
        connection: &Connection,
        remote_dir: &str,
        local_dir: &Path,
        progress: Option<&ProgressFn>,
    ) -> Result<(u64, u64)> {
        match self.open_sftp_or_password_fallback(connection).await? {
            Some(sftp) => {
                let mut file_count = 0u64;
                let mut total_bytes = 0u64;
                Self::download_dir_inner(
                    &*sftp,
                    remote_dir,
                    local_dir,
                    progress,
                    &mut file_count,
                    &mut total_bytes,
                )
                .await?;
                Ok((file_count, total_bytes))
            }
            None => {
                self.scp_download(connection, remote_dir, local_dir, true)
                    .await?;
                let files = dir_file_count(local_dir).await.unwrap_or(0);
                let total_bytes = dir_total_bytes(local_dir).await.unwrap_or(0);
                Ok((files, total_bytes))
            }
        }
    }

    fn download_dir_inner<'a>(
        sftp: &'a dyn crate::services::transport::types::SftpSession,
        remote_dir: &'a str,
        local_dir: &'a Path,
        progress: Option<&'a ProgressFn>,
        file_count: &'a mut u64,
        total_bytes: &'a mut u64,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            // Create local directory
            fs::create_dir_all(local_dir)
                .await
                .with_context(|| format!("create local dir {}", local_dir.display()))?;

            let entries = sftp
                .list(remote_dir)
                .await
                .map_err(|e| anyhow::anyhow!("list {remote_dir}: {e}"))?;

            for entry in entries {
                // Skip . and ..
                if entry.name == "." || entry.name == ".." {
                    continue;
                }
                // Names come from the (untrusted) server. A name containing a
                // separator, or an absolute one (`Path::join` replaces the
                // base), would let a malicious server write anywhere locally.
                if !is_plain_file_name(&entry.name) {
                    warn!("skipping remote entry with unsafe name: {:?}", entry.name);
                    continue;
                }
                let remote_child = format!("{}/{}", remote_dir.trim_end_matches('/'), entry.name);
                let local_child = local_dir.join(&entry.name);

                if entry.is_dir {
                    Self::download_dir_inner(
                        sftp,
                        &remote_child,
                        &local_child,
                        progress,
                        file_count,
                        total_bytes,
                    )
                    .await?;
                } else if entry.is_symlink {
                    warn!("skipping symlink: {remote_child}");
                } else {
                    info!("downloading {remote_child} → {}", local_child.display());

                    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(CHANNEL_CAP);
                    let remote_owned = remote_child.clone();
                    let sftp_read = sftp.read_all(&remote_owned, tx);

                    // Atomic write to a sibling temp file, then rename
                    // on success. Exclusive create so a pre-existing
                    // symlink can't be followed.
                    let temp_path = partial_path(&local_child);
                    let mut file = match open_no_follow_create(&temp_path).await {
                        Ok(f) => f,
                        Err(e) => {
                            return Err(
                                e.context(format!("open {} for writing", local_child.display()))
                            );
                        }
                    };

                    let write_task = async {
                        let mut received = 0u64;
                        while let Some(chunk) = rx.recv().await {
                            file.write_all(&chunk).await?;
                            received += chunk.len() as u64;
                        }
                        file.flush().await?;
                        drop(file);
                        Ok::<u64, anyhow::Error>(received)
                    };

                    // Only move the file into place once BOTH sides succeeded:
                    // a failed SFTP read just closes the channel, which the
                    // writer sees as a normal EOF.
                    let (read_result, write_result) = tokio::join!(sftp_read, write_task);
                    let outcome = match (read_result, write_result) {
                        (Err(e), _) => Err(anyhow::anyhow!("{e}")),
                        (Ok(_), Err(e)) => Err(e),
                        (Ok(_), Ok(n)) => tokio::fs::rename(&temp_path, &local_child)
                            .await
                            .map(|()| n)
                            .context("rename temp file into place"),
                    };
                    let received = match outcome {
                        Ok(n) => n,
                        Err(e) => {
                            let _ = tokio::fs::remove_file(&temp_path).await;
                            return Err(e);
                        }
                    };

                    *file_count += 1;
                    *total_bytes += received;

                    if let Some(ref cb) = progress {
                        cb(*total_bytes, None);
                    }
                }
            }
            Ok(())
        })
    }
}
