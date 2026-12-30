//! Wire protocol framing and HMAC-SHA256 socket authentication for `bssh-mux`.
//!
//! Frames are length-prefixed JSON over a Unix domain socket:
//! `[u32 big-endian length][UTF-8 JSON payload]`, capped at [`MAX_FRAME_LEN`]
//! bytes (4 MiB) to prevent memory exhaustion on malformed or malicious input.

use base64::Engine as _;
use base64::display::Base64Display;
use base64::engine::general_purpose::STANDARD as BASE64;
use hmac::{Hmac, Mac};
use rand::RngCore;
use rand::rngs::OsRng;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use sha2::Sha256;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

/// Maximum allowed wire frame payload size (4 MiB).
pub const MAX_FRAME_LEN: usize = 4 * 1024 * 1024;

/// Maximum raw payload bytes packed into a single replay frame (~2.67 MiB base64),
/// leaving generous headroom below [`MAX_FRAME_LEN`].
pub const MAX_REPLAY_BATCH_RAW_BYTES: usize = 2 * 1024 * 1024;

/// Maximum chunk entries per replay frame so per-chunk JSON metadata cannot push
/// a frame of tiny chunks past [`MAX_FRAME_LEN`].
pub const MAX_REPLAY_BATCH_CHUNKS: usize = 4096;

/// Reusable scratch buffers larger than this are shrunk back after giant frames.
const SCRATCH_SHRINK_THRESHOLD: usize = 64 * 1024;

/// Wire protocol version.
pub const PROTOCOL_VERSION: u32 = 1;

mod b64_arc_bytes {
    use super::*;

    pub(super) fn serialize<S: Serializer>(bytes: &Arc<[u8]>, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(&Base64Display::new(bytes.as_ref(), &BASE64))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<[u8]>, D::Error> {
        struct Visitor;

        impl de::Visitor<'_> for Visitor {
            type Value = Arc<[u8]>;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a standard base64 string")
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                BASE64
                    .decode(v.as_bytes())
                    .map(Arc::from)
                    .map_err(de::Error::custom)
            }
        }

        d.deserialize_str(Visitor)
    }
}

/// A single sequenced chunk of raw PTY output stored in the scrollback ring.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayChunk {
    pub seq: u64,
    pub timestamp_ms: i64,
    #[serde(with = "b64_arc_bytes")]
    pub data: Arc<[u8]>,
}

/// Split `chunks` into wire-safe batches that each serialize well below [`MAX_FRAME_LEN`].
///
/// Always returns at least one batch (possibly empty) so the final batch can be carried in
/// [`MuxServerMsg::Attached`] and any preceding batches streamed as [`MuxServerMsg::ReplayBatch`].
pub fn batch_replay_chunks(chunks: Vec<ReplayChunk>) -> Vec<Vec<ReplayChunk>> {
    let mut batches: Vec<Vec<ReplayChunk>> = Vec::new();
    let mut current: Vec<ReplayChunk> = Vec::new();
    let mut current_bytes: usize = 0;

    let push_piece = |batches: &mut Vec<Vec<ReplayChunk>>,
                      current: &mut Vec<ReplayChunk>,
                      current_bytes: &mut usize,
                      piece: ReplayChunk| {
        let len = piece.data.len();
        if !current.is_empty()
            && (*current_bytes + len > MAX_REPLAY_BATCH_RAW_BYTES
                || current.len() >= MAX_REPLAY_BATCH_CHUNKS)
        {
            batches.push(std::mem::take(current));
            *current_bytes = 0;
        }
        *current_bytes += len;
        current.push(piece);
    };

    for chunk in chunks {
        if chunk.data.len() <= MAX_REPLAY_BATCH_RAW_BYTES {
            push_piece(&mut batches, &mut current, &mut current_bytes, chunk);
        } else {
            for slice in chunk.data.chunks(MAX_REPLAY_BATCH_RAW_BYTES) {
                let piece = ReplayChunk {
                    seq: chunk.seq,
                    timestamp_ms: chunk.timestamp_ms,
                    data: Arc::from(slice),
                };
                push_piece(&mut batches, &mut current, &mut current_bytes, piece);
            }
        }
    }

    if !current.is_empty() || batches.is_empty() {
        batches.push(current);
    }
    batches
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
    /// Intermediate batch of scrollback chunks streamed ahead of [`Self::Attached`]
    /// when total replay exceeds a single wire frame budget.
    ReplayBatch {
        session_id: Uuid,
        chunks: Vec<ReplayChunk>,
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

/// Write a single length-prefixed JSON frame using a reusable `scratch` buffer so
/// `[len_be || payload]` is written in a single `write_all` call.
pub async fn write_frame_with_buf<W, T>(
    writer: &mut W,
    msg: &T,
    scratch: &mut Vec<u8>,
) -> Result<(), ProtocolError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    scratch.clear();
    scratch.extend_from_slice(&[0u8; 4]);
    serde_json::to_writer(&mut *scratch, msg)?;
    let payload_len = scratch.len() - 4;
    if payload_len > MAX_FRAME_LEN {
        scratch.clear();
        if scratch.capacity() > SCRATCH_SHRINK_THRESHOLD {
            scratch.shrink_to(SCRATCH_SHRINK_THRESHOLD);
        }
        return Err(ProtocolError::FrameTooLarge {
            len: payload_len,
            max: MAX_FRAME_LEN,
        });
    }
    scratch[..4].copy_from_slice(&(payload_len as u32).to_be_bytes());
    writer.write_all(scratch).await?;
    writer.flush().await?;
    if scratch.capacity() > SCRATCH_SHRINK_THRESHOLD {
        scratch.clear();
        scratch.shrink_to(SCRATCH_SHRINK_THRESHOLD);
    }
    Ok(())
}

/// Write a single length-prefixed JSON frame and flush `writer`.
pub async fn write_frame<W, T>(writer: &mut W, msg: &T) -> Result<(), ProtocolError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let mut scratch = Vec::new();
    write_frame_with_buf(writer, msg, &mut scratch).await
}

/// Read a single length-prefixed JSON frame from `reader`, reusing `scratch` across calls.
///
/// Returns `Ok(None)` only on a clean EOF at the boundary between frames.
pub async fn read_frame_with_buf<R, T>(
    reader: &mut R,
    scratch: &mut Vec<u8>,
) -> Result<Option<T>, ProtocolError>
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

    scratch.resize(len, 0);
    reader.read_exact(scratch).await?;
    let msg = serde_json::from_slice(scratch)?;
    if scratch.capacity() > SCRATCH_SHRINK_THRESHOLD {
        scratch.clear();
        scratch.shrink_to(SCRATCH_SHRINK_THRESHOLD);
    }
    Ok(Some(msg))
}

/// Read a single length-prefixed JSON frame from `reader`.
///
/// Returns `Ok(None)` only on a clean EOF at the boundary between frames.
pub async fn read_frame<R, T>(reader: &mut R) -> Result<Option<T>, ProtocolError>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let mut scratch = Vec::new();
    read_frame_with_buf(reader, &mut scratch).await
}

#[cfg(test)]
#[path = "protocol_tests.rs"]
mod tests;
