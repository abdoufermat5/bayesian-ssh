//! End-to-end integration test for `bssh-mux attach-or-new` and name-based `attach`.

#![cfg(unix)]

use bssh_mux::client::MuxClient;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test]
async fn attach_or_new_creates_and_reattaches_by_name() {
    let tmp = tempfile::tempdir().expect("create tempdir");
    let socket = tmp.path().join("mux.sock");
    let bin = env!("CARGO_BIN_EXE_bssh-mux");

    let daemon = Command::new(bin)
        .args(["daemon", "--socket"])
        .arg(&socket)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn bssh-mux daemon");
    let _guard = ChildGuard(daemon);

    // Wait for daemon socket & token to become ready.
    let mut ready = false;
    for _ in 0..60 {
        if MuxClient::connect(&socket).await.is_ok() {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(ready, "bssh-mux daemon did not become ready");

    // First attach-or-new creates a new persistent session named `ipa01`, then detaches on stdin EOF.
    let first = Command::new(bin)
        .args(["attach-or-new", "ipa01", "--shell", "/bin/sh", "--socket"])
        .arg(&socket)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run first attach-or-new");
    assert!(
        first.status.success(),
        "first attach-or-new failed: {}",
        String::from_utf8_lossy(&first.stderr)
    );

    let client = MuxClient::connect(&socket).await.expect("connect client");
    let sessions_after_first = client.list_sessions().await.expect("list sessions");
    assert_eq!(sessions_after_first.len(), 1);
    assert_eq!(sessions_after_first[0].name, "ipa01");
    assert!(sessions_after_first[0].alive);
    let created_id = sessions_after_first[0].id;

    // Second attach-or-new with the same name must reattach instead of spawning a duplicate.
    let second = Command::new(bin)
        .args(["attach-or-new", "ipa01", "--socket"])
        .arg(&socket)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run second attach-or-new");
    assert!(
        second.status.success(),
        "second attach-or-new failed: {}",
        String::from_utf8_lossy(&second.stderr)
    );

    let sessions_after_second = client.list_sessions().await.expect("list sessions");
    assert_eq!(sessions_after_second.len(), 1);
    assert_eq!(sessions_after_second[0].id, created_id);

    // Named `attach` must also resolve `ipa01` without requiring a raw UUID.
    let by_name = Command::new(bin)
        .args(["attach", "ipa01", "--socket"])
        .arg(&socket)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run attach by name");
    assert!(
        by_name.status.success(),
        "attach by name failed: {}",
        String::from_utf8_lossy(&by_name.stderr)
    );
}
