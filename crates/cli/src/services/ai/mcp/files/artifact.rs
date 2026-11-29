//! Streaming a remote file onto local disk under a hard byte cap, for `fetch_artifact`.
//!
//! The `SftpFiles` routes stat once and copy at most that many bytes, so a log that
//! keeps growing is cut at its stat size instead of tripping the cap halfway through.

use super::{ArtifactDownload, FileAccess};
use crate::models::Connection;
use anyhow::{Context, Result, anyhow, bail};
use sha2::{Digest, Sha256};
use std::fmt::Display;
use std::future::Future;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::mpsc;

/// Window size of the generic, `read`-based download.
const READ_WINDOW_BYTES: u64 = 256 * 1024;

/// Refuse a file that is already over the cap before any byte moves.
pub(super) fn ensure_within_cap(path: &str, size: u64, max_bytes: u64) -> Result<()> {
    if size > max_bytes {
        bail!("{path} is {size} bytes, exceeding the {max_bytes}-byte artifact cap");
    }
    Ok(())
}

/// Default `FileAccess::download_capped`: pull `path` through `read`, one window at a
/// time, asking for one byte past the cap so a growing file is caught immediately.
pub(super) async fn download_by_reads<F: FileAccess + ?Sized>(
    files: &F,
    conn: &Connection,
    path: &str,
    dest: &Path,
    max_bytes: u64,
) -> Result<ArtifactDownload> {
    let mut sink = ArtifactTempFile::create(dest)?;
    let mut offset = 0u64;
    loop {
        let remaining = max_bytes.saturating_sub(offset);
        let want = remaining.saturating_add(1).min(READ_WINDOW_BYTES) as usize;
        let chunk = files.read(conn, path, offset, want).await?;
        ensure_within_cap(path, chunk.size, max_bytes)?;
        if offset.saturating_add(chunk.data.len() as u64) > max_bytes {
            bail!("{path} exceeded the {max_bytes}-byte artifact cap while streaming");
        }
        if chunk.data.is_empty() {
            break;
        }
        sink.write_chunk(&chunk.data)?;
        offset = offset.saturating_add(chunk.data.len() as u64);
        if offset >= chunk.size {
            break;
        }
    }
    sink.finish()
}

/// Copy the first `size` bytes that `reader` (one sequential SFTP `read_all`) pushes
/// into `rx` to `dest`.
///
/// Bytes past `size` are dropped and the reader is cancelled. A reader error, or no
/// chunk for `idle_timeout`, aborts. A file that ends early (it shrank) keeps what
/// arrived. `dest` is untouched on any failure.
pub(super) async fn copy_stream<R, E>(
    path: &str,
    size: u64,
    reader: R,
    mut rx: mpsc::Receiver<Vec<u8>>,
    dest: &Path,
    idle_timeout: Duration,
) -> Result<ArtifactDownload>
where
    R: Future<Output = Result<u64, E>>,
    E: Display,
{
    let mut sink = ArtifactTempFile::create(dest)?;
    let mut reader = std::pin::pin!(reader);
    let mut finished: Option<Result<u64, E>> = None;
    while sink.bytes < size {
        tokio::select! {
            res = &mut reader, if finished.is_none() => finished = Some(res),
            next = tokio::time::timeout(idle_timeout, rx.recv()) => match next {
                Err(_) => bail!("read {path}: timed out"),
                // Every sender is gone: the reader has returned.
                Ok(None) => break,
                Ok(Some(chunk)) => {
                    let take = (size - sink.bytes).min(chunk.len() as u64) as usize;
                    sink.write_chunk(&chunk[..take])?;
                }
            },
        }
    }
    if sink.bytes < size {
        let res = match finished {
            Some(res) => res,
            None => reader.await,
        };
        res.map_err(|e| anyhow!("read {path}: {e}"))?;
    }
    sink.finish()
}

/// Private (0600) temp file next to `dest` that deletes itself on drop unless committed.
pub(super) struct ArtifactTempFile {
    tmp_path: PathBuf,
    dest: PathBuf,
    file: Option<std::fs::File>,
    hasher: Sha256,
    bytes: u64,
}

impl ArtifactTempFile {
    pub(super) fn create(dest: &Path) -> Result<Self> {
        let parent = dest
            .parent()
            .ok_or_else(|| anyhow!("artifact path has no parent: {}", dest.display()))?;
        std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
        crate::config::enforce_secure_dir(parent);
        let name = dest
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("artifact");
        let tmp_path = parent.join(format!(".{name}.part-{}", uuid::Uuid::new_v4().simple()));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        let file = opts
            .open(&tmp_path)
            .with_context(|| format!("create {}", tmp_path.display()))?;
        crate::config::enforce_secure_file(&tmp_path);
        Ok(Self {
            tmp_path,
            dest: dest.to_path_buf(),
            file: Some(file),
            hasher: Sha256::new(),
            bytes: 0,
        })
    }

    pub(super) fn write_chunk(&mut self, data: &[u8]) -> Result<()> {
        let f = self
            .file
            .as_mut()
            .ok_or_else(|| anyhow!("artifact temp file already closed"))?;
        f.write_all(data)
            .with_context(|| format!("write {}", self.tmp_path.display()))?;
        self.hasher.update(data);
        self.bytes = self.bytes.saturating_add(data.len() as u64);
        Ok(())
    }

    pub(super) fn finish(mut self) -> Result<ArtifactDownload> {
        if let Some(mut f) = self.file.take() {
            f.flush()
                .with_context(|| format!("flush {}", self.tmp_path.display()))?;
        }
        std::fs::rename(&self.tmp_path, &self.dest).with_context(|| {
            format!(
                "move {} to {}",
                self.tmp_path.display(),
                self.dest.display()
            )
        })?;
        crate::config::enforce_secure_file(&self.dest);
        let digest: String = self
            .hasher
            .finalize_reset()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Ok(ArtifactDownload {
            bytes: self.bytes,
            sha256: digest,
        })
    }
}

impl Drop for ArtifactTempFile {
    fn drop(&mut self) {
        if self.file.take().is_some() {
            let _ = std::fs::remove_file(&self.tmp_path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDLE: Duration = Duration::from_secs(5);

    /// A reader that sends `chunks`, then ends with `end` (`None` = never returns).
    async fn reader(
        tx: mpsc::Sender<Vec<u8>>,
        chunks: Vec<Vec<u8>>,
        end: Option<Result<u64, String>>,
    ) -> Result<u64, String> {
        for chunk in chunks {
            if tx.send(chunk).await.is_err() {
                return Err("sink channel closed".into());
            }
        }
        match end {
            Some(res) => res,
            None => std::future::pending().await,
        }
    }

    fn sha256_hex(data: &[u8]) -> String {
        Sha256::digest(data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// Nothing but `dest` (if present) may remain: no `.part-` leftovers.
    fn leftovers(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".part-"))
            .collect()
    }

    #[tokio::test]
    async fn copies_every_chunk_and_hashes_the_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("out.bin");
        let data: Vec<u8> = (0..=255u8).cycle().take(10_000).collect();
        let (tx, rx) = mpsc::channel(4);
        let chunks = data.chunks(3000).map(<[u8]>::to_vec).collect();
        let got = copy_stream(
            "/f",
            data.len() as u64,
            reader(tx, chunks, Some(Ok(0))),
            rx,
            &dest,
            IDLE,
        )
        .await
        .unwrap();
        assert_eq!(got.bytes, data.len() as u64);
        assert_eq!(got.sha256, sha256_hex(&data));
        assert_eq!(std::fs::read(&dest).unwrap(), data);
        assert!(leftovers(dir.path()).is_empty());
    }

    #[tokio::test]
    async fn a_growing_file_is_cut_at_its_stat_size_and_the_reader_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("grow.log");
        let (tx, rx) = mpsc::channel(4);
        // Never returns, like a reader still streaming a log that keeps growing.
        let chunks = vec![vec![b'a'; 600], vec![b'b'; 600], vec![b'c'; 600]];
        let got = copy_stream("/g", 1000, reader(tx, chunks, None), rx, &dest, IDLE)
            .await
            .unwrap();
        assert_eq!(got.bytes, 1000);
        let mut want = vec![b'a'; 600];
        want.extend_from_slice(&[b'b'; 400]);
        assert_eq!(std::fs::read(&dest).unwrap(), want);
    }

    #[tokio::test]
    async fn a_file_that_shrank_keeps_what_arrived() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("short.bin");
        let (tx, rx) = mpsc::channel(4);
        let got = copy_stream(
            "/s",
            100,
            reader(tx, vec![vec![7; 40]], Some(Ok(40))),
            rx,
            &dest,
            IDLE,
        )
        .await
        .unwrap();
        assert_eq!(got.bytes, 40);
        assert_eq!(std::fs::read(&dest).unwrap(), vec![7; 40]);
    }

    #[tokio::test]
    async fn a_reader_error_leaves_no_file_behind() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("err.bin");
        let (tx, rx) = mpsc::channel(4);
        let end = Some(Err("SFTP read: connection reset".to_string()));
        let err = copy_stream(
            "/e",
            100,
            reader(tx, vec![vec![1; 10]], end),
            rx,
            &dest,
            IDLE,
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("connection reset"), "{err}");
        assert!(!dest.exists());
        assert!(leftovers(dir.path()).is_empty());
    }

    #[tokio::test]
    async fn a_stalled_reader_times_out_and_leaves_no_file_behind() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("stall.bin");
        let (tx, rx) = mpsc::channel(4);
        let idle = Duration::from_millis(50);
        let err = copy_stream(
            "/t",
            100,
            reader(tx, vec![vec![1; 10]], None),
            rx,
            &dest,
            idle,
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("timed out"), "{err}");
        assert!(!dest.exists());
        assert!(leftovers(dir.path()).is_empty());
    }

    #[tokio::test]
    async fn an_empty_file_never_polls_the_reader() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("empty.bin");
        let (_tx, rx) = mpsc::channel::<Vec<u8>>(1);
        let never = std::future::poll_fn(|_| -> std::task::Poll<Result<u64, String>> {
            panic!("the reader must not run for an empty file")
        });
        let got = copy_stream("/z", 0, never, rx, &dest, IDLE).await.unwrap();
        assert_eq!(got.bytes, 0);
        assert_eq!(got.sha256, sha256_hex(b""));
        assert!(dest.exists());
    }

    #[test]
    fn a_file_over_the_cap_is_refused_up_front() {
        assert!(ensure_within_cap("/f", 10, 10).is_ok());
        let err = ensure_within_cap("/f", 11, 10).unwrap_err();
        assert!(
            err.to_string()
                .contains("exceeding the 10-byte artifact cap")
        );
    }
}
