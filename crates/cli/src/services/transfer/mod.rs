//! File transfer service built on the `SftpSession` transport abstraction.
//!
//! Provides `upload` and `download` with optional progress callbacks.
//! Callers supply a `ProgressFn` closure that receives `(bytes_done, total_bytes)`
//! on each chunk; pass `None` to skip progress reporting.

use std::future::Future;
use std::io::IsTerminal;
use std::path::Path;
use std::pin::Pin;
use std::time::Duration;

use anyhow::Result;
use tracing::{debug, info};

use crate::config::AppConfig;
use crate::models::Connection;
use crate::services::transport::scp_impl;
use crate::services::transport::{
    ExecOptions, RusshTransport, SshTransport, TransportError, TransportKind, pick_kind,
};

mod download;
mod local;
mod upload;

use local::{
    dir_file_count, dir_total_bytes, is_plain_file_name, open_no_follow_create, partial_path,
    reject_traversal,
};

/// Matches `russh_sftp`'s `MAX_WRITE_LENGTH` (255 KiB) so each upload chunk
/// fits into a single `SSH_FXP_WRITE` RPC without splitting.
pub(super) const CHUNK_SIZE: usize = 261_120;
pub(super) const CHANNEL_CAP: usize = 16; // outstanding chunks in flight
pub(super) const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

pub type ProgressFn = Box<dyn Fn(u64, Option<u64>) + Send + Sync + 'static>;

/// A progress callback that can be shared across per-file `on_chunk` closures.
pub(super) type SharedProgress = std::sync::Arc<dyn Fn(u64, Option<u64>) + Send + Sync>;

/// A boxed, `Send` future with a borrowed lifetime.
pub(super) type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Resume offset and destination permissions for a single-file upload.
#[derive(Debug, Clone, Copy)]
pub(crate) struct UploadWriteOptions {
    pub offset: u64,
    pub mode: u32,
}

/// Immutable context threaded through a recursive directory upload.
#[derive(Clone, Copy)]
pub(super) struct UploadDirContext<'a> {
    pub(super) mode: u32,
    pub(super) progress: Option<&'a SharedProgress>,
    pub(super) done: &'a std::sync::Arc<std::sync::atomic::AtomicU64>,
    pub(super) expected: u64,
}

/// Per-tree counters advanced while walking a directory upload.
#[derive(Default)]
pub(super) struct UploadCounters {
    pub(super) file_count: u64,
    pub(super) total_bytes: u64,
}

pub struct TransferService {
    pub(super) config: AppConfig,
}

impl TransferService {
    pub fn new(config: AppConfig) -> Result<Self> {
        Ok(Self { config })
    }

    // ──────────────────────────────────────────────────────────────────────
    // Upload: local → remote
    // ──────────────────────────────────────────────────────────────────────

    // ──────────────────────────────────────────────────────────────────────
    // SCP fallback: used when SFTP is unavailable (e.g. interactive bastion)
    // ──────────────────────────────────────────────────────────────────────

    /// Upload via SCP (bastion-aware). Falls back to this when SFTP is not
    /// available on the subprocess transport.
    pub async fn scp_upload(
        &self,
        connection: &Connection,
        local_path: &Path,
        remote_path: &str,
        recursive: bool,
    ) -> Result<()> {
        info!(
            "scp upload {} → {}:{} (recursive={recursive})",
            local_path.display(),
            connection.host,
            remote_path,
        );
        scp_impl::scp_upload(
            &self.config,
            connection,
            local_path,
            remote_path,
            recursive,
            self.config.auth.agent_socket.as_deref(),
        )
        .await
    }

    /// Download via SCP (bastion-aware).
    pub async fn scp_download(
        &self,
        connection: &Connection,
        remote_path: &str,
        local_path: &Path,
        recursive: bool,
    ) -> Result<()> {
        info!(
            "scp download {}:{} → {} (recursive={recursive})",
            connection.host,
            remote_path,
            local_path.display(),
        );
        scp_impl::scp_download(
            &self.config,
            connection,
            remote_path,
            local_path,
            recursive,
            self.config.auth.agent_socket.as_deref(),
        )
        .await
    }

    /// Returns `true` when SFTP is available for this connection, `false`
    /// when the caller should use SCP instead.
    pub fn has_sftp(&self, connection: &Connection) -> bool {
        let kind = pick_kind(connection, &self.config);
        !matches!(kind, TransportKind::Subprocess)
    }

    // ──────────────────────────────────────────────────────────────────────
    // Internal: resolve transport and open SFTP session
    // ──────────────────────────────────────────────────────────────────────

    async fn open_sftp_transport(
        &self,
        connection: &Connection,
    ) -> std::result::Result<Box<dyn crate::services::transport::types::SftpSession>, TransportError>
    {
        let conn = connection.clone();
        crate::services::transport::execute_with_fallback(connection, &self.config, |transport| {
            let conn_clone = conn.clone();
            Box::pin(async move { transport.open_sftp(&conn_clone).await })
        })
        .await
    }

    /// Open native SFTP, or return `None` when the caller should use SCP.
    ///
    /// SCP is used when SFTP is unavailable, and also when a password host's
    /// native auth fails (`Permanent`) so the unlocked vault can answer via
    /// askpass. A locked vault is returned as an error before either path runs.
    pub(crate) async fn open_sftp_or_password_fallback(
        &self,
        connection: &Connection,
    ) -> Result<Option<Box<dyn crate::services::transport::types::SftpSession>>> {
        let allow_prompt = std::io::stdin().is_terminal();
        let password_in_use =
            !crate::services::credentials::askpass_env(&self.config, connection, allow_prompt)?
                .is_empty();
        if !self.has_sftp(connection) {
            return Ok(None);
        }
        match self.open_sftp_transport(connection).await {
            Ok(sftp) => Ok(Some(sftp)),
            Err(TransportError::Fallback(_)) => Ok(None),
            Err(e @ TransportError::Permanent(_)) if password_in_use => {
                debug!("native SFTP failed on a password host ({e}); falling back to SCP");
                Ok(None)
            }
            Err(e) => Err(anyhow::anyhow!("{e}")),
        }
    }

    /// Open a native SFTP session with non-interactive / timeout limits
    /// (for GUI callers that have no TTY for interactive auth prompts).
    pub(crate) async fn open_sftp_limited(
        &self,
        connection: &Connection,
        opts: &ExecOptions,
    ) -> std::result::Result<Box<dyn crate::services::transport::types::SftpSession>, TransportError>
    {
        let native = RusshTransport::new(self.config.clone());
        native.open_sftp_limited(connection, opts).await
    }
}

#[cfg(test)]
mod tests;
