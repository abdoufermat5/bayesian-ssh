//! Native SFTP & fallback I/O helpers for [`super::RemoteSftpState`].

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::models::Connection;
use bayesian_ssh::services::TransferService;
use bayesian_ssh::services::sftp_shared::{self, RemoteFileEntry};
use bayesian_ssh::services::transport::{
    ExecOptions, RemoteEntry, SftpSession, TransportError, execute_with_fallback,
};
use chrono::{DateTime, Utc};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use uuid::Uuid;

use super::{RemoteSftpEntry, SftpInner};

const SFTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const SFTP_OP_TIMEOUT: Duration = Duration::from_secs(30);
const STREAM_CHUNK_SIZE: usize = 256 * 1024;
const STREAM_CHANNEL_CAP: usize = 12;
const PROGRESS_THROTTLE_INTERVAL: Duration = Duration::from_millis(60);
const PROGRESS_THROTTLE_BYTES: u64 = 1024 * 1024;

struct ProgressThrottle {
    last_bump: Instant,
    last_bytes: u64,
}

impl ProgressThrottle {
    fn new() -> Self {
        Self {
            last_bump: Instant::now(),
            last_bytes: 0,
        }
    }

    fn should_bump(&mut self, bytes_done: u64) -> bool {
        if bytes_done.saturating_sub(self.last_bytes) >= PROGRESS_THROTTLE_BYTES
            || self.last_bump.elapsed() >= PROGRESS_THROTTLE_INTERVAL
        {
            self.last_bytes = bytes_done;
            self.last_bump = Instant::now();
            true
        } else {
            false
        }
    }
}

pub(super) async fn open_native_sftp(
    conn: &Connection,
    cfg: &AppConfig,
) -> Result<Arc<dyn SftpSession>, TransportError> {
    let opts = ExecOptions {
        timeout: Some(SFTP_OP_TIMEOUT),
        connect_timeout: Some(SFTP_CONNECT_TIMEOUT),
        non_interactive: true,
        ..ExecOptions::default()
    };
    let boxed = execute_with_fallback(conn, cfg, |transport| {
        let c = conn.clone();
        let o = opts.clone();
        Box::pin(async move { transport.open_sftp_limited(&c, &o).await })
    })
    .await?;
    Ok(Arc::from(boxed))
}

pub(super) async fn list_entries_with_fallback(
    session: Option<&Arc<dyn SftpSession>>,
    cfg: &AppConfig,
    conn: &Connection,
    path: &str,
) -> Result<Vec<RemoteSftpEntry>> {
    if let Some(sftp) = session {
        let raw = tokio::time::timeout(SFTP_OP_TIMEOUT, sftp.list(path))
            .await
            .map_err(|_| anyhow!("Remote directory listing timed out"))?
            .map_err(|e| anyhow!(e))?;
        let mut entries: Vec<RemoteSftpEntry> = raw
            .into_iter()
            .filter(|e| e.name != "." && e.name != "..")
            .map(remote_entry_to_sftp)
            .collect();
        sort_entries(&mut entries);
        return Ok(entries);
    }

    let cfg_owned = cfg.clone();
    let name = conn.name.clone();
    let path_owned = path.to_string();
    let raw = tokio::task::spawn_blocking(move || {
        sftp_shared::list_remote_directory(&cfg_owned, &name, &path_owned)
    })
    .await
    .context("SFTP listing worker panicked")?
    .map_err(|e| anyhow!(e))?;

    let mut entries: Vec<RemoteSftpEntry> = raw.into_iter().map(file_entry_to_sftp).collect();
    sort_entries(&mut entries);
    Ok(entries)
}

pub(super) async fn mkdir_with_fallback(
    session: Option<&Arc<dyn SftpSession>>,
    cfg: &AppConfig,
    conn: &Connection,
    target: &str,
) -> Result<()> {
    let valid = sftp_shared::validate_remote_path(target, false).map_err(|e| anyhow!(e))?;
    if let Some(sftp) = session {
        tokio::time::timeout(SFTP_OP_TIMEOUT, sftp.mkdir(valid, 0o755))
            .await
            .map_err(|_| anyhow!("Remote mkdir timed out"))?
            .map_err(|e| anyhow!(e))
    } else {
        sftp_shared::create_remote_directory(cfg, &conn.name, valid)
            .await
            .map_err(|e| anyhow!(e))
    }
}

pub(super) async fn delete_with_fallback(
    session: Option<&Arc<dyn SftpSession>>,
    cfg: &AppConfig,
    conn: &Connection,
    remote_path: &str,
    is_dir: bool,
) -> Result<()> {
    let valid = sftp_shared::validate_remote_path(remote_path, false).map_err(|e| anyhow!(e))?;
    if let Some(sftp) = session {
        tokio::time::timeout(SFTP_OP_TIMEOUT, sftp.remove(valid))
            .await
            .map_err(|_| anyhow!("Remote delete timed out"))?
            .map_err(|e| anyhow!(e))
    } else {
        sftp_shared::delete_remote_entry(cfg, &conn.name, valid, is_dir)
            .await
            .map_err(|e| anyhow!(e))
    }
}

pub(super) fn validate_rename_paths(from: &str, to: &str) -> Result<(String, String)> {
    let valid_from = sftp_shared::validate_remote_path(from, false).map_err(|e| anyhow!(e))?;
    let valid_to = sftp_shared::validate_remote_path(to, false).map_err(|e| anyhow!(e))?;
    Ok((valid_from.to_string(), valid_to.to_string()))
}

pub(super) async fn rename_with_fallback(
    session: Option<&Arc<dyn SftpSession>>,
    cfg: &AppConfig,
    conn: &Connection,
    from: &str,
    to: &str,
) -> Result<()> {
    let (valid_from, valid_to) = validate_rename_paths(from, to)?;
    if valid_from == valid_to {
        return Ok(());
    }
    if let Some(sftp) = session {
        tokio::time::timeout(SFTP_OP_TIMEOUT, sftp.rename(&valid_from, &valid_to))
            .await
            .map_err(|_| anyhow!("Remote rename timed out"))?
            .map_err(|e| anyhow!(e))
    } else {
        sftp_shared::rename_remote_entry(cfg, &conn.name, &valid_from, &valid_to)
            .await
            .map_err(|e| anyhow!(e))
    }
}

pub(super) async fn stream_upload_native(
    sftp: Arc<dyn SftpSession>,
    local_path: &Path,
    remote_path: &str,
    inner: Arc<Mutex<SftpInner>>,
    job_id: Uuid,
) -> Result<u64> {
    let mut file = tokio::fs::File::open(local_path)
        .await
        .with_context(|| format!("failed to open local file {}", local_path.display()))?;
    let (tx, rx) = mpsc::channel::<Vec<u8>>(STREAM_CHANNEL_CAP);
    let done = Arc::new(AtomicU64::new(0));
    let done_cb = Arc::clone(&done);
    let inner_cb = Arc::clone(&inner);
    let throttle = Arc::new(Mutex::new(ProgressThrottle::new()));

    let on_chunk: Box<dyn Fn(usize) + Send + Sync> = Box::new(move |n| {
        let total = done_cb.fetch_add(n as u64, Ordering::Relaxed) + n as u64;
        let bump = throttle
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .should_bump(total);
        if bump && let Ok(mut guard) = inner_cb.lock() {
            guard.update_transfer(job_id, |j| j.bytes_done = total);
        }
    });

    let read_fut = async move {
        let mut buf = Vec::with_capacity(STREAM_CHUNK_SIZE);
        loop {
            buf.clear();
            let n = file.read_buf(&mut buf).await.context("local read error")?;
            if n == 0 {
                break;
            }
            let chunk = std::mem::replace(&mut buf, Vec::with_capacity(STREAM_CHUNK_SIZE));
            tx.send(chunk)
                .await
                .map_err(|_| anyhow!("upload channel closed"))?;
        }
        Ok::<(), anyhow::Error>(())
    };

    let write_fut = async move {
        sftp.write_all(remote_path, 0, rx, 0o644, Some(on_chunk))
            .await
            .map_err(|e| anyhow!(e))
    };

    let (_, written) = tokio::try_join!(read_fut, write_fut)?;
    Ok(written)
}

pub(super) async fn upload_fallback(
    cfg: &AppConfig,
    conn: &Connection,
    local_path: &Path,
    remote_path: &str,
    inner: Arc<Mutex<SftpInner>>,
    job_id: Uuid,
) -> Result<u64> {
    let transfer = TransferService::new(cfg.clone())?;
    let throttle = Arc::new(Mutex::new(ProgressThrottle::new()));
    let progress = Box::new(move |done: u64, total: Option<u64>| {
        let bump = throttle
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .should_bump(done);
        if let Ok(mut guard) = inner.lock() {
            if bump {
                guard.update_transfer(job_id, |j| {
                    j.bytes_done = done;
                    if let Some(t) = total {
                        j.bytes_total = t;
                    }
                });
            } else {
                guard.update_transfer_silent(job_id, |j| {
                    j.bytes_done = done;
                    if let Some(t) = total {
                        j.bytes_total = t;
                    }
                });
            }
        }
    });
    transfer
        .upload(conn, local_path, remote_path, 0, 0o644, Some(progress))
        .await
}

pub(super) async fn stream_download_native(
    sftp: Arc<dyn SftpSession>,
    remote_path: &str,
    local_path: &Path,
    inner: Arc<Mutex<SftpInner>>,
    job_id: Uuid,
) -> Result<u64> {
    if let Ok(meta) = sftp.stat(remote_path).await
        && let Ok(mut guard) = inner.lock()
    {
        guard.update_transfer(job_id, |j| {
            if j.bytes_total == 0 {
                j.bytes_total = meta.size;
            }
        });
    }

    let mut file = tokio::fs::File::create(local_path)
        .await
        .with_context(|| format!("failed to create local file {}", local_path.display()))?;
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(STREAM_CHANNEL_CAP);

    let read_fut = async move { sftp.read_all(remote_path, tx).await.map_err(|e| anyhow!(e)) };
    let write_fut = async move {
        let mut written = 0u64;
        let mut throttle = ProgressThrottle::new();
        while let Some(chunk) = rx.recv().await {
            file.write_all(&chunk).await.context("local write error")?;
            written += chunk.len() as u64;
            if throttle.should_bump(written)
                && let Ok(mut guard) = inner.lock()
            {
                guard.update_transfer(job_id, |j| j.bytes_done = written);
            }
        }
        file.flush().await.context("local flush error")?;
        Ok::<u64, anyhow::Error>(written)
    };

    let (_, written) = tokio::try_join!(read_fut, write_fut)?;
    Ok(written)
}

fn remote_entry_to_sftp(entry: RemoteEntry) -> RemoteSftpEntry {
    RemoteSftpEntry {
        name: entry.name,
        path: entry.path.to_string_lossy().into_owned(),
        is_dir: entry.is_dir,
        size: entry.size,
        permissions: format_unix_mode(entry.mode, entry.is_dir, entry.is_symlink),
        modified: format_unix_timestamp(entry.modified_unix),
    }
}

fn file_entry_to_sftp(entry: RemoteFileEntry) -> RemoteSftpEntry {
    RemoteSftpEntry {
        name: entry.name,
        path: entry.path,
        is_dir: entry.is_dir,
        size: entry.size,
        permissions: entry.permissions,
        modified: entry.modified,
    }
}

fn sort_entries(entries: &mut [RemoteSftpEntry]) {
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
            .then_with(|| a.name.cmp(&b.name))
    });
}

/// Join a remote directory path and child name with clean POSIX `/` normalization.
pub fn join_remote_path(base: &str, name: &str) -> String {
    let clean_name = name.trim().trim_start_matches('/');
    let trimmed_base = base.trim();
    if trimmed_base.is_empty() || trimmed_base == "." {
        clean_name.to_string()
    } else if trimmed_base == "/" {
        format!("/{clean_name}")
    } else {
        format!("{}/{clean_name}", trimmed_base.trim_end_matches('/'))
    }
}

/// Compute the POSIX parent directory of a remote path.
pub fn parent_remote_path(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed == "/" || trimmed == "~" || trimmed == "~/" {
        return "/".to_string();
    }
    if trimmed == "." {
        return "..".to_string();
    }
    let no_trailing = trimmed.trim_end_matches('/');
    match no_trailing.rsplit_once('/') {
        Some(("", _)) => "/".to_string(),
        Some((parent, _)) => parent.to_string(),
        None => ".".to_string(),
    }
}

/// Format Unix permission bits into an `ls -l` style 10-char string (e.g. `drwxr-xr-x`).
pub fn format_unix_mode(mode: u32, is_dir: bool, is_symlink: bool) -> String {
    let kind = if is_symlink {
        'l'
    } else if is_dir {
        'd'
    } else {
        '-'
    };
    let bits = [
        (0o400, 'r'),
        (0o200, 'w'),
        (0o100, 'x'),
        (0o040, 'r'),
        (0o020, 'w'),
        (0o010, 'x'),
        (0o004, 'r'),
        (0o002, 'w'),
        (0o001, 'x'),
    ];
    let mut out = String::with_capacity(10);
    out.push(kind);
    for (mask, ch) in bits {
        out.push(if mode & mask != 0 { ch } else { '-' });
    }
    out
}

fn format_unix_timestamp(ts: Option<i64>) -> String {
    ts.and_then(|secs| DateTime::<Utc>::from_timestamp(secs, 0))
        .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "-".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_rename_paths_rejects_empty_control_and_protected() {
        assert!(validate_rename_paths("", "/tmp/b").is_err());
        assert!(validate_rename_paths("/tmp/a", "   ").is_err());
        assert!(validate_rename_paths("/tmp/a\nb", "/tmp/c").is_err());
        assert!(validate_rename_paths("/", "/tmp/root").is_err());
        assert!(validate_rename_paths("/tmp/a", "~").is_err());
        assert!(validate_rename_paths("/tmp/..", "/tmp/b").is_err());

        let (from, to) =
            validate_rename_paths(" /var/log/a.txt ", "/var/log/b.txt").expect("valid paths");
        assert_eq!(from, "/var/log/a.txt");
        assert_eq!(to, "/var/log/b.txt");
    }
}
