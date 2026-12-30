//! End-to-end integration tests for 4 MiB scrollback reattach and PTY I/O in `bssh-mux`.

#![cfg(unix)]

use bssh_mux::client::{MuxClient, MuxEvent};
use bssh_mux::ring::DEFAULT_RING_CAPACITY_BYTES;
use bssh_mux::server::MuxServer;
use std::time::Duration;
use tokio::time::timeout;

#[tokio::test]
async fn full_4mib_scrollback_ring_reattaches_without_frame_too_large() {
    let tmp = tempfile::tempdir().expect("create tempdir");
    let socket = tmp.path().join("mux-4mib.sock");

    let server = MuxServer::new(socket.clone());
    let server_task = tokio::spawn(async move {
        let _ = server.run().await;
    });

    // Wait for daemon socket & token to appear.
    let client1 = {
        let mut connected = None;
        for _ in 0..80 {
            if let Ok(c) = MuxClient::connect(&socket).await {
                connected = Some(c);
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        connected.expect("connect to local MuxServer")
    };

    let session_id = client1
        .create_session("big-ring", 120, 34, Some("/bin/sh".into()))
        .await
        .expect("create session");
    let _attached1 = client1.attach(session_id, 0).await.expect("initial attach");
    let mut rx1 = client1
        .take_event_rx()
        .await
        .expect("take initial event rx");

    // Emit > 4 MiB of output (overflowing the 4 MiB ring so it sits at full capacity),
    // followed by a distinct sentinel line whose literal text does not appear in the
    // echoed command string itself.
    let cmd = "head -c 4300000 /dev/zero | tr '\\0' 'X'; printf '\\nBSSH_4MIB_%s\\n' 'DONE'\n";
    client1
        .send_input(session_id, cmd.as_bytes())
        .await
        .expect("send 4 MiB generator command");

    // Wait until the live stream observes the sentinel.
    let mut tail = Vec::new();
    timeout(Duration::from_secs(15), async {
        while let Some(ev) = rx1.recv().await {
            if let MuxEvent::Output { data, .. } = ev {
                tail.extend_from_slice(&data);
                if tail.len() > 256 {
                    let drop_n = tail.len() - 256;
                    tail.drain(..drop_n);
                }
                if tail
                    .windows(b"BSSH_4MIB_DONE".len())
                    .any(|w| w == b"BSSH_4MIB_DONE")
                {
                    break;
                }
            }
        }
    })
    .await
    .expect("timed out waiting for 4 MiB PTY output");

    // Reattach from a fresh client with last_seen_seq = 0:
    // previously failed with ProtocolError::FrameTooLarge because 4 MiB JSON int-array
    // exceeded MAX_FRAME_LEN (and even base64 4 MiB exceeded a single 4 MiB frame).
    let client2 = MuxClient::connect(&socket)
        .await
        .expect("connect second client");
    let reattached = timeout(Duration::from_secs(10), client2.attach(session_id, 0))
        .await
        .expect("reattach timed out")
        .expect("reattach on full 4 MiB ring must succeed");

    let replayed_bytes: usize = reattached.replay_chunks.iter().map(|c| c.data.len()).sum();
    assert!(
        replayed_bytes > 3 * 1024 * 1024 && replayed_bytes <= DEFAULT_RING_CAPACITY_BYTES,
        "expected nearly full 4 MiB replay, got {replayed_bytes} bytes"
    );

    // Verify sentinel is present at the tail of the reattached scrollback.
    let mut end_slice = Vec::new();
    for chunk in reattached.replay_chunks.iter().rev().take(4).rev() {
        end_slice.extend_from_slice(&chunk.data);
    }
    assert!(
        end_slice
            .windows(b"BSSH_4MIB_DONE".len())
            .any(|w| w == b"BSSH_4MIB_DONE"),
        "sentinel missing from reattached 4 MiB scrollback"
    );

    // Verify resize via dedicated writer/controller thread works cleanly.
    client2
        .resize(session_id, 132, 43)
        .await
        .expect("resize session");
    let _ = client2.kill_session(session_id).await;
    drop(client1);
    drop(client2);
    server_task.abort();
}
