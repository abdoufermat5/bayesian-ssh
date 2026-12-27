//! Wire protocol framing and HMAC-SHA256 socket authentication for `bssh-mux`.
//!
//! Frames are length-prefixed JSON over a Unix domain socket:
//! `[u32 big-endian length][UTF-8 JSON payload]`, capped at [`MAX_FRAME_LEN`]
//! bytes (4 MiB) to prevent memory exhaustion on malformed or malicious input.

use hmac::{Hmac, Mac};
use rand::RngCore;
use rand::rngs::OsRng;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

/// Maximum allowed wire frame payload size (4 MiB).
pub const MAX_FRAME_LEN: usize = 4 * 1024 * 1024;

/// Wire protocol version.
pub const PROTOCOL_VERSION: u32 = 1;

/// A single sequenced chunk of raw PTY output stored in the scrollback ring.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayChunk {
    pub seq: u64,
    pub timestamp_ms: i64,
    pub data: Vec<u8>,
}

/// Summary metadata for a live or recently exited multiplexer session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MuxSessionInfo {
    pub id: Uuid,
    pub name: String,
    pub cols: u16,
    pub rows: u16,
    pub created_at_ms: i64,
    pub alive: bool,
    pub exit_code: Option<i32>,
    pub latest_seq: u64,
    pub last_cwd: Option<String>,
    pub last_command_marker: Option<String>,
    pub attached_clients: usize,
}

/// Messages sent from a `bssh-mux` client to the daemon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MuxClientMsg {
    Auth {
        token_hmac: String,
        nonce: String,
    },
    CreateSession {
        name: String,
        cols: u16,
        rows: u16,
        shell: Option<String>,
    },
    Attach {
        session_id: Uuid,
        last_seen_seq: u64,
    },
    Detach {
        session_id: Uuid,
    },
    Input {
        session_id: Uuid,
        data_b64: String,
    },
    Resize {
        session_id: Uuid,
        cols: u16,
        rows: u16,
    },
    ListSessions,
    KillSession {
        session_id: Uuid,
    },
    Ping,
}

/// Messages sent from the `bssh-mux` daemon to a client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MuxServerMsg {
    AuthOk,
    AuthErr {
        reason: String,
    },
    SessionCreated {
        session_id: Uuid,
        name: String,
    },
    Attached {
        session_id: Uuid,
        replay_chunks: Vec<ReplayChunk>,
        cols: u16,
        rows: u16,
    },
    Output {
        session_id: Uuid,
        seq: u64,
        data_b64: String,
    },
    Sessions {
        items: Vec<MuxSessionInfo>,
    },
    Exited {
        session_id: Uuid,
        code: Option<i32>,
    },
    Error {
        message: String,
    },
    Pong,
}

/// Errors produced by wire framing or authentication helpers.
#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("frame length {len} bytes exceeds maximum {max} bytes")]
    FrameTooLarge { len: usize, max: usize },
    #[error("invalid hexadecimal encoding")]
    InvalidHex,
    #[error("HMAC key error")]
    InvalidKey,
}

/// Current Unix epoch time in milliseconds (clamped at 0 if clock precedes epoch).
pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

/// Lowercase hexadecimal encoder.
pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Strict hexadecimal decoder (accepts upper or lower case, rejects whitespace/odd length).
pub fn hex_decode(input: &str) -> Result<Vec<u8>, ProtocolError> {
    let bytes = input.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err(ProtocolError::InvalidHex);
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.as_chunks::<2>().0 {
        let hi = decode_nibble(chunk[0]).ok_or(ProtocolError::InvalidHex)?;
        let lo = decode_nibble(chunk[1]).ok_or(ProtocolError::InvalidHex)?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn decode_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Generate a cryptographically random 128-bit hex nonce.
pub fn generate_nonce() -> String {
    let mut buf = [0u8; 16];
    OsRng.fill_bytes(&mut buf);
    hex_encode(&buf)
}

/// Generate a cryptographically random 256-bit hex shared socket token.
pub fn generate_secret_token() -> String {
    let mut buf = [0u8; 32];
    OsRng.fill_bytes(&mut buf);
    hex_encode(&buf)
}

/// Compute lowercase-hex HMAC-SHA256(secret, nonce).
pub fn compute_auth_hmac(secret: &[u8], nonce: &str) -> String {
    let mut mac =
        HmacSha256::new_from_slice(secret).expect("HMAC-SHA256 accepts keys of any length");
    mac.update(nonce.as_bytes());
    let result = mac.finalize().into_bytes();
    hex_encode(&result)
}

/// Constant-time verification of a hex-encoded HMAC-SHA256 tag over `nonce`.
pub fn verify_auth_hmac(secret: &[u8], nonce: &str, token_hmac_hex: &str) -> bool {
    if nonce.is_empty() || token_hmac_hex.is_empty() {
        return false;
    }
    let Ok(provided) = hex_decode(token_hmac_hex) else {
        return false;
    };
    let Ok(mut mac) = HmacSha256::new_from_slice(secret) else {
        return false;
    };
    mac.update(nonce.as_bytes());
    let expected = mac.finalize().into_bytes();
    constant_time_eq(&expected, &provided)
}

/// Constant-time byte-slice equality comparison.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Write a single length-prefixed JSON frame and flush `writer`.
pub async fn write_frame<W, T>(writer: &mut W, msg: &T) -> Result<(), ProtocolError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let payload = serde_json::to_vec(msg)?;
    if payload.len() > MAX_FRAME_LEN {
        return Err(ProtocolError::FrameTooLarge {
            len: payload.len(),
            max: MAX_FRAME_LEN,
        });
    }
    let len_be = (payload.len() as u32).to_be_bytes();
    writer.write_all(&len_be).await?;
    writer.write_all(&payload).await?;
    writer.flush().await?;
    Ok(())
}

/// Read a single length-prefixed JSON frame from `reader`.
///
/// Returns `Ok(None)` only on a clean EOF at the boundary between frames.
pub async fn read_frame<R, T>(reader: &mut R) -> Result<Option<T>, ProtocolError>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let mut first = [0u8; 1];
    if reader.read(&mut first).await? == 0 {
        return Ok(None);
    }
    let mut len_buf = [0u8; 4];
    len_buf[0] = first[0];
    reader.read_exact(&mut len_buf[1..]).await?;

    let len = u32::from_be_bytes(len_buf) as usize;
    if len > MAX_FRAME_LEN {
        return Err(ProtocolError::FrameTooLarge {
            len,
            max: MAX_FRAME_LEN,
        });
    }

    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).await?;
    let msg = serde_json::from_slice(&payload)?;
    Ok(Some(msg))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::duplex;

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
}
