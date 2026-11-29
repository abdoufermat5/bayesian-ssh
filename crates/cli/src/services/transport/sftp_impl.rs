//! SFTP session backed by `russh-sftp`.
//!
//! `RusshSftpSession` wraps a `russh_sftp::client::SftpSession` and implements
//! the `SftpSession` trait so callers stay transport-agnostic.

use anyhow::anyhow;
use async_trait::async_trait;
use russh_sftp::client::SftpSession as RawSftp;
use russh_sftp::protocol::OpenFlags;
use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::{OnceCell, mpsc};
use tracing::debug;

use super::types::{RemoteEntry, SftpSession, TransportError};

/// Matches `russh_sftp`'s `MAX_READ_LENGTH` (255 KiB) so each sequential read
/// fills a single `SSH_FXP_READ` RPC instead of fragmenting into 32 KiB chunks.
const SFTP_READ_BUF_SIZE: usize = 261_120;

// ──────────────────────────────────────────────────────────────────────────────
// Helper — convert russh_sftp errors to TransportError
// ──────────────────────────────────────────────────────────────────────────────

fn sftp_err(e: russh_sftp::client::error::Error) -> TransportError {
    TransportError::Permanent(anyhow!("SFTP error: {e}"))
}

fn expand_tilde_with_home(path: &str, home: &str) -> String {
    let base = home.trim_end_matches('/');
    let rest = path
        .strip_prefix("~/")
        .or_else(|| (path == "~").then_some(""))
        .unwrap_or("");
    if rest.is_empty() {
        if base.is_empty() {
            "/".to_string()
        } else {
            base.to_string()
        }
    } else if base.is_empty() {
        format!("/{rest}")
    } else {
        format!("{base}/{rest}")
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// RusshSftpSession
// ──────────────────────────────────────────────────────────────────────────────

/// `Arc`-wrapped so the session can be kept alive while individual file handles
/// are open (which hold a clone).
pub struct RusshSftpSession {
    inner: Arc<RawSftp>,
    /// Lazily resolved remote `$HOME` via `SSH_FXP_REALPATH(".")` so `~` and
    /// `~/...` work over the shell-less SFTP protocol.
    home: OnceCell<String>,
}

impl RusshSftpSession {
    pub fn new(inner: RawSftp) -> Self {
        Self {
            inner: Arc::new(inner),
            home: OnceCell::new(),
        }
    }

    async fn resolve_path<'a>(&self, path: &'a str) -> Result<Cow<'a, str>, TransportError> {
        if path != "~" && !path.starts_with("~/") {
            return Ok(Cow::Borrowed(path));
        }
        let home = self
            .home
            .get_or_try_init(|| async { self.inner.canonicalize(".").await.map_err(sftp_err) })
            .await?;
        Ok(Cow::Owned(expand_tilde_with_home(path, home)))
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// SftpSession impl
// ──────────────────────────────────────────────────────────────────────────────

#[async_trait]
impl SftpSession for RusshSftpSession {
    async fn list(&self, path: &str) -> Result<Vec<RemoteEntry>, TransportError> {
        let resolved = self.resolve_path(path).await?;
        let read_dir = self
            .inner
            .read_dir(resolved.as_ref())
            .await
            .map_err(sftp_err)?;
        let entries = read_dir
            .into_iter()
            .map(|entry| {
                let meta = entry.metadata();
                let ft = meta.file_type();
                RemoteEntry {
                    name: entry.file_name(),
                    path: PathBuf::from(resolved.as_ref()).join(entry.file_name()),
                    is_dir: ft.is_dir(),
                    is_symlink: ft.is_symlink(),
                    size: meta.size.unwrap_or(0),
                    mode: meta.permissions.unwrap_or(0),
                    modified_unix: meta.mtime.map(|t| t as i64),
                }
            })
            .collect();
        Ok(entries)
    }

    async fn stat(&self, path: &str) -> Result<RemoteEntry, TransportError> {
        let resolved = self.resolve_path(path).await?;
        let meta = self
            .inner
            .metadata(resolved.as_ref())
            .await
            .map_err(sftp_err)?;
        let ft = meta.file_type();
        let name = PathBuf::from(resolved.as_ref())
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| resolved.as_ref().to_owned());
        Ok(RemoteEntry {
            name,
            path: PathBuf::from(resolved.as_ref()),
            is_dir: ft.is_dir(),
            is_symlink: ft.is_symlink(),
            size: meta.size.unwrap_or(0),
            mode: meta.permissions.unwrap_or(0),
            modified_unix: meta.mtime.map(|t| t as i64),
        })
    }

    async fn mkdir(&self, path: &str, _mode: u32) -> Result<(), TransportError> {
        let resolved = self.resolve_path(path).await?;
        // russh_sftp's create_dir does not accept a mode parameter; the server
        // applies its own umask. Pass the desired mode via set_metadata after.
        self.inner
            .create_dir(resolved.as_ref())
            .await
            .map_err(sftp_err)?;
        Ok(())
    }

    async fn remove(&self, path: &str) -> Result<(), TransportError> {
        let resolved = self.resolve_path(path).await?;
        // Try file removal first; fall back to directory removal.
        match self.inner.remove_file(resolved.as_ref()).await {
            Ok(()) => Ok(()),
            Err(_) => self
                .inner
                .remove_dir(resolved.as_ref())
                .await
                .map_err(sftp_err),
        }
    }

    async fn rename(&self, from: &str, to: &str) -> Result<(), TransportError> {
        let from = self.resolve_path(from).await?;
        let to = self.resolve_path(to).await?;
        self.inner
            .rename(from.as_ref(), to.as_ref())
            .await
            .map_err(sftp_err)
    }

    async fn chmod(&self, path: &str, mode: u32) -> Result<(), TransportError> {
        let resolved = self.resolve_path(path).await?;
        let attrs = russh_sftp::protocol::FileAttributes {
            permissions: Some(mode),
            ..Default::default()
        };
        self.inner
            .set_metadata(resolved.as_ref(), attrs)
            .await
            .map_err(sftp_err)
    }

    async fn read_all(
        &self,
        path: &str,
        sink: mpsc::Sender<Vec<u8>>,
    ) -> Result<u64, TransportError> {
        let resolved = self.resolve_path(path).await?;
        let mut file = self.inner.open(resolved.as_ref()).await.map_err(sftp_err)?;
        let mut total: u64 = 0;

        loop {
            let mut chunk = Vec::with_capacity(SFTP_READ_BUF_SIZE);
            let n = file
                .read_buf(&mut chunk)
                .await
                .map_err(|e| TransportError::Permanent(anyhow!("SFTP read: {e}")))?;
            if n == 0 {
                break;
            }
            total += n as u64;
            debug!("sftp read_all: {n} bytes from {path} (total {total})");
            sink.send(chunk).await.map_err(|_| {
                TransportError::Permanent(anyhow!("SFTP read: sink channel closed"))
            })?;
        }

        file.shutdown()
            .await
            .map_err(|e| TransportError::Permanent(anyhow!("SFTP close: {e}")))?;
        Ok(total)
    }

    async fn read_range(
        &self,
        path: &str,
        offset: u64,
        max_bytes: usize,
    ) -> Result<Vec<u8>, TransportError> {
        if max_bytes == 0 {
            return Ok(Vec::new());
        }
        let resolved = self.resolve_path(path).await?;
        let mut file = self.inner.open(resolved.as_ref()).await.map_err(sftp_err)?;
        if offset > 0 {
            file.seek(std::io::SeekFrom::Start(offset))
                .await
                .map_err(|e| TransportError::Permanent(anyhow!("SFTP seek: {e}")))?;
        }
        let buf_len = max_bytes.min(SFTP_READ_BUF_SIZE);
        let mut out = Vec::with_capacity(buf_len);
        let mut buf = vec![0u8; buf_len];
        while out.len() < max_bytes {
            let remaining = max_bytes - out.len();
            let to_read = remaining.min(buf.len());
            let n = file
                .read(&mut buf[..to_read])
                .await
                .map_err(|e| TransportError::Permanent(anyhow!("SFTP read: {e}")))?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n]);
        }
        file.shutdown()
            .await
            .map_err(|e| TransportError::Permanent(anyhow!("SFTP close: {e}")))?;
        Ok(out)
    }

    async fn write_all(
        &self,
        path: &str,
        offset: u64,
        mut source: mpsc::Receiver<Vec<u8>>,
        mode: u32,
        on_chunk: Option<Box<dyn Fn(usize) + Send + Sync>>,
    ) -> Result<u64, TransportError> {
        // Open or create the file; seek to `offset` for resume support.
        let attrs = russh_sftp::protocol::FileAttributes {
            permissions: Some(mode),
            ..Default::default()
        };

        let flags = if offset == 0 {
            // Fresh write: create + truncate
            OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::TRUNCATE
        } else {
            // Resume: write + create (no truncate)
            OpenFlags::WRITE | OpenFlags::CREATE
        };

        let resolved = self.resolve_path(path).await?;
        let mut file = self
            .inner
            .open_with_flags_and_attributes(resolved.as_ref(), flags, attrs)
            .await
            .map_err(sftp_err)?;

        if offset > 0 {
            file.seek(std::io::SeekFrom::Start(offset))
                .await
                .map_err(|e| TransportError::Permanent(anyhow!("SFTP seek: {e}")))?;
        }

        let mut total: u64 = 0;
        while let Some(chunk) = source.recv().await {
            file.write_all(&chunk)
                .await
                .map_err(|e| TransportError::Permanent(anyhow!("SFTP write: {e}")))?;
            total += chunk.len() as u64;
            if let Some(cb) = on_chunk.as_ref() {
                cb(chunk.len());
            }
            debug!(
                "sftp write_all: {} bytes to {path} (total {total})",
                chunk.len()
            );
        }

        file.sync_all()
            .await
            .map_err(|e| TransportError::Permanent(anyhow!("SFTP sync: {e}")))?;
        file.shutdown()
            .await
            .map_err(|e| TransportError::Permanent(anyhow!("SFTP close: {e}")))?;
        Ok(total)
    }
}

#[cfg(test)]
mod tests {
    use super::expand_tilde_with_home;

    #[test]
    fn expands_tilde_against_resolved_sftp_home() {
        assert_eq!(expand_tilde_with_home("~", "/home/alice"), "/home/alice");
        assert_eq!(expand_tilde_with_home("~/", "/home/alice"), "/home/alice");
        assert_eq!(
            expand_tilde_with_home("~/flemmard.png", "/home/alice"),
            "/home/alice/flemmard.png"
        );
        assert_eq!(
            expand_tilde_with_home("~/sub/dir", "/home/alice/"),
            "/home/alice/sub/dir"
        );
        assert_eq!(expand_tilde_with_home("~", "/"), "/");
        assert_eq!(expand_tilde_with_home("~/file.txt", "/"), "/file.txt");
    }
}
