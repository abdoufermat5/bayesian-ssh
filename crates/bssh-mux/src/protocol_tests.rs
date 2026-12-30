use super::*;
use std::sync::Arc;
use tokio::io::{AsyncWriteExt, duplex};

#[tokio::test]
async fn frame_round_trip_and_clean_eof() {
    let (mut client_io, mut server_io) = duplex(4096);

    let sent = MuxClientMsg::CreateSession {
        name: "ops".into(),
        cols: 120,
        rows: 40,
        shell: Some("/bin/bash".into()),
    };
    write_frame(&mut client_io, &sent).await.unwrap();
    drop(client_io);

    let received: Option<MuxClientMsg> = read_frame(&mut server_io).await.unwrap();
    assert_eq!(received, Some(sent));

    let eof: Option<MuxClientMsg> = read_frame(&mut server_io).await.unwrap();
    assert_eq!(eof, None);
}

#[tokio::test]
async fn read_frame_rejects_oversized_payload() {
    let (mut writer, mut reader) = duplex(1024);
    let huge_len = ((MAX_FRAME_LEN + 1) as u32).to_be_bytes();
    writer.write_all(&huge_len).await.unwrap();
    writer.flush().await.unwrap();

    let err = read_frame::<_, MuxServerMsg>(&mut reader)
        .await
        .expect_err("oversized frame must be rejected");
    assert!(matches!(
        err,
        ProtocolError::FrameTooLarge { len, max }
        if len == MAX_FRAME_LEN + 1 && max == MAX_FRAME_LEN
    ));
}

#[tokio::test]
async fn write_frame_rejects_oversized_payload() {
    let (mut writer, _reader) = duplex(1024);
    let msg = MuxServerMsg::Error {
        message: "x".repeat(MAX_FRAME_LEN + 16),
    };
    let err = write_frame(&mut writer, &msg)
        .await
        .expect_err("oversized outbound frame must be rejected");
    assert!(matches!(err, ProtocolError::FrameTooLarge { .. }));
}

#[tokio::test]
async fn read_frame_errors_on_truncated_header() {
    let (mut writer, mut reader) = duplex(64);
    writer.write_all(&[0x00, 0x01]).await.unwrap();
    drop(writer);

    let err = read_frame::<_, MuxServerMsg>(&mut reader)
        .await
        .expect_err("truncated frame header must error");
    assert!(matches!(err, ProtocolError::Io(_)));
}

#[test]
fn hmac_auth_verification() {
    let secret = b"super-secret-socket-token";
    let nonce = "0123456789abcdef0123456789abcdef";
    let tag = compute_auth_hmac(secret, nonce);

    assert!(verify_auth_hmac(secret, nonce, &tag));
    assert!(verify_auth_hmac(secret, nonce, &tag.to_ascii_uppercase()));
    assert!(!verify_auth_hmac(b"wrong-secret", nonce, &tag));
    assert!(!verify_auth_hmac(secret, "different-nonce", &tag));
    assert!(!verify_auth_hmac(secret, "", &tag));
    assert!(!verify_auth_hmac(secret, nonce, "not-valid-hex!"));
    assert!(!verify_auth_hmac(secret, nonce, "abcd"));

    let mut tampered = tag.into_bytes();
    tampered[0] = if tampered[0] == b'0' { b'1' } else { b'0' };
    let tampered = String::from_utf8(tampered).unwrap();
    assert!(!verify_auth_hmac(secret, nonce, &tampered));
}

#[test]
fn replay_chunk_serializes_data_as_compact_base64() {
    let raw = vec![0xffu8; 4096];
    let chunk = ReplayChunk {
        seq: 42,
        timestamp_ms: 1_700_000_000_000,
        data: Arc::from(raw.as_slice()),
    };
    let json = serde_json::to_string(&chunk).unwrap();
    // Base64 of 4096 bytes is 5464 chars + ~50 bytes metadata (vs ~16,400 bytes as a JSON int array).
    assert!(
        json.len() < 5600,
        "expected compact base64 JSON, got {} bytes",
        json.len()
    );
    assert!(json.contains("\"data\":\""));
    let back: ReplayChunk = serde_json::from_str(&json).unwrap();
    assert_eq!(back, chunk);
}

#[test]
fn batch_replay_chunks_keeps_every_4mib_frame_under_max_frame_len() {
    let session_id = Uuid::new_v4();
    // 1024 chunks * 4 KiB = full 4 MiB ring.
    let chunks: Vec<ReplayChunk> = (1..=1024u64)
        .map(|seq| ReplayChunk {
            seq,
            timestamp_ms: 1_700_000_000_000 + seq as i64,
            data: Arc::from(vec![b'A'; 4096]),
        })
        .collect();

    let batches = batch_replay_chunks(chunks);
    assert!(batches.len() >= 2, "4 MiB ring should split across batches");
    let mut total_bytes = 0usize;
    for batch in batches {
        total_bytes += batch.iter().map(|c| c.data.len()).sum::<usize>();
        let msg = MuxServerMsg::Attached {
            session_id,
            replay_chunks: batch,
            cols: 120,
            rows: 34,
        };
        let encoded = serde_json::to_vec(&msg).unwrap();
        assert!(
            encoded.len() <= MAX_FRAME_LEN,
            "batch frame {} bytes exceeded MAX_FRAME_LEN {}",
            encoded.len(),
            MAX_FRAME_LEN
        );
    }
    assert_eq!(total_bytes, 4 * 1024 * 1024);

    // Also verify a single 4 MiB chunk is split safely below MAX_FRAME_LEN.
    let single = vec![ReplayChunk {
        seq: 1,
        timestamp_ms: 1,
        data: Arc::from(vec![b'Z'; 4 * 1024 * 1024]),
    }];
    let single_batches = batch_replay_chunks(single);
    assert_eq!(single_batches.len(), 2);
    for batch in single_batches {
        let encoded = serde_json::to_vec(&MuxServerMsg::ReplayBatch {
            session_id,
            chunks: batch,
        })
        .unwrap();
        assert!(encoded.len() <= MAX_FRAME_LEN);
    }
}
