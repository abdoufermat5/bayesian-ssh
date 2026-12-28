//! Single-file and recursive SFTP upload methods for [`TransferService`].

use std::path::Path;

use anyhow::{Context, Result};
use tokio::fs;
use tokio::io::AsyncReadExt;
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use super::{
    BoxFuture, CHANNEL_CAP, CHUNK_SIZE, ProgressFn, SharedProgress, TransferService,
    UploadCounters, UploadDirContext, UploadWriteOptions, dir_file_count, dir_total_bytes,
};
use crate::models::Connection;

impl TransferService {
    /// Upload `local_path` to `remote_path` on `connection`.
    ///
    /// `offset` can be non-zero to resume an interrupted upload.
    /// `mode` is the Unix permission bits for the remote file (e.g. `0o644`).
    pub async fn upload(
        &self,
        connection: &Connection,
        local_path: &Path,
        remote_path: &str,
        offset: u64,
        mode: u32,
        progress: Option<ProgressFn>,
    ) -> Result<u64> {
        match self.open_sftp_or_password_fallback(connection).await? {
            Some(sftp) => {
                self.upload_on(
                    &*sftp,
                    connection,
                    local_path,
                    remote_path,
                    UploadWriteOptions { offset, mode },
                    progress,
                )
                .await
            }
            None => {
                self.scp_upload(connection, local_path, remote_path, false)
                    .await?;
                let written = fs::metadata(local_path)
                    .await
                    .map(|m| m.len().saturating_sub(offset))
                    .unwrap_or(0);
                Ok(written)
            }
        }
    }

    /// Upload over an already-open SFTP session.
    ///
    /// `connection` is used only for logging. Callers that must resolve the
    /// remote destination (e.g. `stat` it) reuse their session here instead of
    /// paying for a second handshake.
    pub(crate) async fn upload_on(
        &self,
        sftp: &dyn crate::services::transport::types::SftpSession,
        connection: &Connection,
        local_path: &Path,
        remote_path: &str,
        write: UploadWriteOptions,
        progress: Option<ProgressFn>,
    ) -> Result<u64> {
        let UploadWriteOptions { offset, mode } = write;
        let total = fs::metadata(local_path)
            .await
            .with_context(|| format!("stat {}", local_path.display()))?
            .len();

        info!(
            "upload {} → {}:{} ({} bytes, offset {offset})",
            local_path.display(),
            connection.host,
            remote_path,
            total,
        );

        let (tx, rx) = mpsc::channel::<Vec<u8>>(CHANNEL_CAP);

        // Spawn a reader that feeds chunks into the channel. We keep
        // ownership of a small in-flight budget (CHANNEL_CAP) so a
        // slow downstream writer does NOT cause the reader to block
        // indefinitely on a full bounded channel. If `tx.send`
        // fails, the writer has hung up and we stop reading.
        let local_path_owned = local_path.to_path_buf();
        let reader_handle = tokio::spawn(async move {
            let mut file = fs::File::open(&local_path_owned).await?;
            if offset > 0 {
                use tokio::io::AsyncSeekExt;
                file.seek(std::io::SeekFrom::Start(offset)).await?;
            }
            let mut buf = vec![0u8; CHUNK_SIZE];
            loop {
                let n = file.read(&mut buf).await?;
                if n == 0 {
                    break;
                }
                if tx.send(buf[..n].to_vec()).await.is_err() {
                    // The writer hung up (error or cancellation); stop
                    // reading so the task can complete.
                    break;
                }
            }
            Ok::<(), anyhow::Error>(())
        });

        // Stream chunks straight from the reader to the SFTP writer.
        // We report progress inline via the `on_chunk` callback (called
        // once per chunk written by the SFTP session). The previous
        // design used a second mpsc channel for progress, which added a
        // back-pressure hop and could hang when the writer was slow.
        let bytes_counter = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(offset));
        let on_chunk: Option<Box<dyn Fn(usize) + Send + Sync>> = if let Some(cb) = progress {
            let counter = bytes_counter.clone();
            Some(Box::new(move |n| {
                let total_now =
                    counter.fetch_add(n as u64, std::sync::atomic::Ordering::Relaxed) + n as u64;
                cb(total_now, Some(total));
            }))
        } else {
            None
        };

        let written = sftp
            .write_all(remote_path, offset, rx, mode, on_chunk)
            .await
            .map_err(|e| anyhow::anyhow!("{e}"))?;

        // A local read error drops the sender, which the writer cannot tell
        // apart from EOF — so a failed reader means the remote file is
        // truncated and must be reported. (Early exit because the writer hung
        // up returns `Ok`.)
        reader_handle
            .await
            .context("upload reader task")?
            .with_context(|| format!("read {}", local_path.display()))?;

        info!("upload complete: {written} bytes written to {remote_path}");
        Ok(written)
    }

    // ──────────────────────────────────────────────────────────────────────
    // Download: remote → local
    // ──────────────────────────────────────────────────────────────────────

    /// Recursively upload a local directory to a remote path.
    ///
    /// Returns `(files_transferred, total_bytes)`.
    pub async fn upload_recursive(
        &self,
        connection: &Connection,
        local_dir: &Path,
        remote_dir: &str,
        mode: u32,
        progress: Option<ProgressFn>,
    ) -> Result<(u64, u64)> {
        let expected = dir_total_bytes(local_dir).await?;
        match self.open_sftp_or_password_fallback(connection).await? {
            Some(sftp) => {
                self.upload_recursive_on(&*sftp, local_dir, remote_dir, mode, progress, expected)
                    .await
            }
            None => {
                self.scp_upload(connection, local_dir, remote_dir, true)
                    .await?;
                let files = dir_file_count(local_dir).await.unwrap_or(0);
                Ok((files, expected))
            }
        }
    }

    /// Recursively upload over an already-open SFTP session.
    ///
    /// `expected` is the total byte size of the local tree, precomputed by the
    /// caller so whole-tree progress can be reported without walking the tree
    /// a second time. `bytes_done` is cumulative across the whole tree.
    pub(crate) async fn upload_recursive_on(
        &self,
        sftp: &dyn crate::services::transport::types::SftpSession,
        local_dir: &Path,
        remote_dir: &str,
        mode: u32,
        progress: Option<ProgressFn>,
        expected: u64,
    ) -> Result<(u64, u64)> {
        let shared: Option<SharedProgress> = progress.map(std::sync::Arc::from);
        let done = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let mut counters = UploadCounters::default();
        let ctx = UploadDirContext {
            mode,
            progress: shared.as_ref(),
            done: &done,
            expected,
        };
        Self::upload_dir_inner(sftp, local_dir, remote_dir, ctx, &mut counters).await?;
        Ok((counters.file_count, counters.total_bytes))
    }

    fn upload_dir_inner<'a>(
        sftp: &'a dyn crate::services::transport::types::SftpSession,
        local_dir: &'a Path,
        remote_dir: &'a str,
        ctx: UploadDirContext<'a>,
        counters: &'a mut UploadCounters,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            // Create the remote directory (ignore "already exists" errors)
            match sftp.mkdir(remote_dir, 0o755).await {
                Ok(()) => debug!("created remote dir {remote_dir}"),
                Err(_) => debug!("remote dir {remote_dir} may already exist, continuing"),
            }

            let mut entries = fs::read_dir(local_dir)
                .await
                .with_context(|| format!("read local dir {}", local_dir.display()))?;

            while let Some(entry) = entries.next_entry().await? {
                // Use the entry's metadata (no second stat call) to avoid
                // a TOCTOU race where the file is replaced between
                // `read_dir` and `fs::metadata`.
                let file_type = entry.file_type().await?;
                let name = entry.file_name();
                let name_str = name.to_string_lossy();
                let local_child = entry.path();
                let remote_child = format!("{}/{}", remote_dir.trim_end_matches('/'), name_str);

                if file_type.is_dir() {
                    Self::upload_dir_inner(sftp, &local_child, &remote_child, ctx, counters)
                        .await?;
                } else if file_type.is_file() {
                    info!("uploading {} → {remote_child}", local_child.display());

                    let (tx, rx) = mpsc::channel::<Vec<u8>>(CHANNEL_CAP);
                    let local_owned = local_child.clone();
                    let reader = tokio::spawn(async move {
                        let mut file = fs::File::open(&local_owned).await?;
                        let mut buf = vec![0u8; CHUNK_SIZE];
                        loop {
                            let n = file.read(&mut buf).await?;
                            if n == 0 {
                                break;
                            }
                            if tx.send(buf[..n].to_vec()).await.is_err() {
                                break;
                            }
                        }
                        Ok::<(), anyhow::Error>(())
                    });

                    // Report progress per chunk, cumulative across the whole
                    // tree, so the bar advances smoothly instead of jumping
                    // once per file.
                    let expected = ctx.expected;
                    let on_chunk: Option<Box<dyn Fn(usize) + Send + Sync>> =
                        ctx.progress.map(|cb| {
                            let cb = std::sync::Arc::clone(cb);
                            let done = std::sync::Arc::clone(ctx.done);
                            Box::new(move |n: usize| {
                                let now = done
                                    .fetch_add(n as u64, std::sync::atomic::Ordering::Relaxed)
                                    + n as u64;
                                cb(now, Some(expected));
                            }) as Box<dyn Fn(usize) + Send + Sync>
                        });

                    let written = sftp
                        .write_all(&remote_child, 0, rx, ctx.mode, on_chunk)
                        .await
                        .map_err(|e| anyhow::anyhow!("{e}"))?;

                    reader.await?.context("upload reader task")?;

                    counters.file_count += 1;
                    counters.total_bytes += written;
                } else if file_type.is_symlink() {
                    warn!("skipping symlink: {}", local_child.display());
                }
            }
            Ok(())
        })
    }

    // ──────────────────────────────────────────────────────────────────────
    // Recursive download: remote directory → local directory
    // ──────────────────────────────────────────────────────────────────────
}
