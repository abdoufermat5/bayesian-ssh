//! Local filesystem helpers for uploads and downloads.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;

use anyhow::{Context, Result};
use tokio::fs;

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

// ─────────────────────────────────────────────────────────────────────────────
// Path-traversal guard + symlink-safe local open
// ─────────────────────────────────────────────────────────────────────────────

/// Total size in bytes of every regular file under `dir`, recursively.
///
/// Symlinks and special files are skipped (they are not uploaded either), so
/// the result is exactly what `upload_dir_inner` will transfer and can be
/// reported as the progress total.
pub(super) fn dir_total_bytes(dir: &Path) -> BoxFuture<'_, Result<u64>> {
    Box::pin(async move {
        let mut total = 0u64;
        let mut entries = fs::read_dir(dir)
            .await
            .with_context(|| format!("read local dir {}", dir.display()))?;
        while let Some(entry) = entries.next_entry().await? {
            let file_type = entry.file_type().await?;
            if file_type.is_dir() {
                total += dir_total_bytes(&entry.path()).await?;
            } else if file_type.is_file() {
                total += entry.metadata().await?.len();
            }
        }
        Ok(total)
    })
}

/// Count of every regular file under `dir`, recursively. Same skip rules as
/// [`dir_total_bytes`], so SCP fallbacks can report a real file count.
pub(super) fn dir_file_count(dir: &Path) -> BoxFuture<'_, Result<u64>> {
    Box::pin(async move {
        let mut files = 0u64;
        let mut entries = fs::read_dir(dir)
            .await
            .with_context(|| format!("read local dir {}", dir.display()))?;
        while let Some(entry) = entries.next_entry().await? {
            let file_type = entry.file_type().await?;
            if file_type.is_dir() {
                files += dir_file_count(&entry.path()).await?;
            } else if file_type.is_file() {
                files += 1;
            }
        }
        Ok(files)
    })
}

/// Reject paths whose segments include `..`. We don't try to canonicalize
/// the path (which would defeat relative paths) — we only forbid the
/// obvious escape sequences.
pub(super) fn reject_traversal(p: &str) -> std::result::Result<(), &'static str> {
    for segment in p.split(['/', '\\']) {
        if segment == ".." {
            return Err("path contains '..' segment");
        }
    }
    Ok(())
}

/// True when `name` is a single, plain path component (no separators, not
/// absolute, not `.`/`..`, no NUL) and is therefore safe to `join` onto a
/// local directory.
pub(super) fn is_plain_file_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0'])
}

/// Sibling temp path for an in-progress download: `<dest>.<pid>.<n>.bssh-partial`.
/// The per-process counter keeps concurrent downloads to the same target
/// from sharing (and corrupting) one temp file.
pub(super) fn partial_path(dest: &Path) -> std::path::PathBuf {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut s = dest.as_os_str().to_owned();
    s.push(format!(".{}.{n}.bssh-partial", std::process::id()));
    s.into()
}

/// Create a fresh local file for writing without ever following a
/// symlink. A stale entry left by a crashed run is unlinked first (unlink
/// removes a symlink itself, not its target), then the file is created with
/// `O_CREAT|O_EXCL`, which fails rather than follow anything planted in
/// between. This avoids hard-coding the per-architecture `O_NOFOLLOW` value.
pub(super) async fn open_no_follow_create(path: &Path) -> Result<tokio::fs::File> {
    match tokio::fs::remove_file(path).await {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(anyhow::Error::from(e).context(format!("remove stale {}", path.display())));
        }
    }
    tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .await
        .with_context(|| format!("create {} for writing", path.display()))
}
