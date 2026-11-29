use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use tokio::sync::mpsc;

use super::{CHUNK_SIZE, TransferService, is_plain_file_name, partial_path, reject_traversal};
use crate::config::AppConfig;
use crate::models::Connection;
use crate::services::transport::types::{RemoteEntry, SftpSession, TransportError};

type ProgressLog = Arc<Mutex<Vec<(u64, Option<u64>)>>>;

struct FakeDownloadSftp {
    chunks: Vec<Vec<u8>>,
    stat_size: Option<u64>,
}

#[async_trait]
impl SftpSession for FakeDownloadSftp {
    async fn list(&self, _path: &str) -> Result<Vec<RemoteEntry>, TransportError> {
        unreachable!("not used in download_on tests")
    }

    async fn stat(&self, path: &str) -> Result<RemoteEntry, TransportError> {
        match self.stat_size {
            Some(size) => Ok(RemoteEntry {
                name: "file.bin".into(),
                path: PathBuf::from(path),
                is_dir: false,
                is_symlink: false,
                size,
                mode: 0o644,
                modified_unix: None,
            }),
            None => Err(TransportError::Permanent(anyhow::anyhow!("no stat"))),
        }
    }

    async fn mkdir(&self, _path: &str, _mode: u32) -> Result<(), TransportError> {
        unreachable!("not used in download_on tests")
    }

    async fn remove(&self, _path: &str) -> Result<(), TransportError> {
        unreachable!("not used in download_on tests")
    }

    async fn rename(&self, _from: &str, _to: &str) -> Result<(), TransportError> {
        unreachable!("not used in download_on tests")
    }

    async fn chmod(&self, _path: &str, _mode: u32) -> Result<(), TransportError> {
        unreachable!("not used in download_on tests")
    }

    async fn read_all(
        &self,
        _path: &str,
        sink: mpsc::Sender<Vec<u8>>,
    ) -> Result<u64, TransportError> {
        let mut total = 0u64;
        for chunk in &self.chunks {
            total += chunk.len() as u64;
            sink.send(chunk.clone())
                .await
                .map_err(|_| TransportError::Permanent(anyhow::anyhow!("sink closed")))?;
        }
        Ok(total)
    }

    async fn read_range(
        &self,
        _path: &str,
        _offset: u64,
        _max_bytes: usize,
    ) -> Result<Vec<u8>, TransportError> {
        unreachable!("not used in download_on tests")
    }

    async fn write_all(
        &self,
        _path: &str,
        _offset: u64,
        _source: mpsc::Receiver<Vec<u8>>,
        _mode: u32,
        _on_chunk: Option<Box<dyn Fn(usize) + Send + Sync>>,
    ) -> Result<u64, TransportError> {
        unreachable!("not used in download_on tests")
    }
}

#[test]
fn chunk_size_matches_russh_sftp_max_write_length() {
    assert_eq!(CHUNK_SIZE, 261_120);
}

#[test]
fn remote_names_must_be_single_components() {
    assert!(is_plain_file_name("report.txt"));
    assert!(is_plain_file_name("..hidden"));
    assert!(!is_plain_file_name(""));
    assert!(!is_plain_file_name("."));
    assert!(!is_plain_file_name(".."));
    assert!(!is_plain_file_name("../../.bashrc"));
    assert!(!is_plain_file_name("/etc/cron.d/x"));
    assert!(!is_plain_file_name("a\\b"));
}

#[test]
fn partial_paths_are_unique_siblings() {
    let a = partial_path(Path::new("/dl/file.bin"));
    let b = partial_path(Path::new("/dl/file.bin"));
    assert_ne!(a, b);
    assert_eq!(a.parent(), Some(Path::new("/dl")));
    assert!(a.to_string_lossy().ends_with(".bssh-partial"));
}

#[test]
fn rejects_traversal_segments() {
    assert!(reject_traversal("../etc/passwd").is_err());
    assert!(reject_traversal("/foo/../bar").is_err());
    assert!(reject_traversal("foo\\..\\bar").is_err());
    assert!(reject_traversal("/absolute/path").is_ok());
    assert!(reject_traversal("relative/path").is_ok());
    assert!(reject_traversal("..hidden").is_ok()); // not a traversal
    assert!(reject_traversal("a..b").is_ok()); // not a segment
}

#[tokio::test]
async fn download_on_throttles_progress_and_emits_final_byte() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("out.bin");
    let svc = TransferService::new(AppConfig::default()).unwrap();
    let conn = Connection::new("srv".into(), "example.com".into(), "alice".into(), 22);

    // 20 rapid chunks totalling 2000 bytes should be throttled well below 20
    // callbacks while still emitting the final total exactly once.
    let chunks: Vec<Vec<u8>> = (0..20).map(|i| vec![i as u8; 100]).collect();
    let sftp = Box::new(FakeDownloadSftp {
        chunks,
        stat_size: Some(2000),
    });

    let events: ProgressLog = Arc::new(Mutex::new(Vec::new()));
    let events_cb = Arc::clone(&events);
    let written = svc
        .download_on(
            sftp,
            &conn,
            "/remote/out.bin",
            &dest,
            Some(Box::new(move |done, total| {
                events_cb.lock().unwrap().push((done, total));
            })),
        )
        .await
        .unwrap();

    assert_eq!(written, 2000);
    let recorded = events.lock().unwrap().clone();
    assert!(
        recorded.len() < 20,
        "expected throttled callbacks, got {}",
        recorded.len()
    );
    assert_eq!(recorded.last().copied(), Some((2000, Some(2000))));
    assert_eq!(
        recorded.iter().filter(|(done, _)| *done == 2000).count(),
        1,
        "final progress must not be duplicated"
    );
}

#[tokio::test]
async fn download_on_flushes_final_progress_when_remote_size_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("unknown-size.bin");
    let svc = TransferService::new(AppConfig::default()).unwrap();
    let conn = Connection::new("srv".into(), "example.com".into(), "alice".into(), 22);

    let chunks: Vec<Vec<u8>> = (0..10).map(|_| vec![0xAA; 64]).collect();
    let sftp = Box::new(FakeDownloadSftp {
        chunks,
        stat_size: None,
    });

    let events: ProgressLog = Arc::new(Mutex::new(Vec::new()));
    let events_cb = Arc::clone(&events);
    let written = svc
        .download_on(
            sftp,
            &conn,
            "/remote/unknown-size.bin",
            &dest,
            Some(Box::new(move |done, total| {
                events_cb.lock().unwrap().push((done, total));
            })),
        )
        .await
        .unwrap();

    assert_eq!(written, 640);
    let recorded = events.lock().unwrap().clone();
    assert!(recorded.len() < 10);
    assert_eq!(recorded.last().copied(), Some((640, None)));
}
