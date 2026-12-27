//! Pure-Rust AWS SSM Session Manager WebSocket binary message codec.
//!
//! Implements the `AgentMessage` binary wire framing protocol used by AWS
//! Systems Manager Session Manager so terminal I/O, acknowledgements, and
//! resize events can be framed without spawning the external Go plugin.
//!
//! Wire layout (all integers big-endian):
//! - `0..4`:   `HeaderLength` (`u32`, fixed value `116`)
//! - `4..36`:  `MessageType` (32-byte ASCII, right-padded with spaces)
//! - `36..40`: `SchemaVersion` (`u32`, typically `1`)
//! - `40..48`: `CreatedDate` (`u64`, Unix epoch milliseconds)
//! - `48..56`: `SequenceNumber` (`i64`)
//! - `56..64`: `Flags` (`u64`: bit 0 = SYN, bit 1 = FIN)
//! - `64..80`: `MessageId` (16-byte UUID)
//! - `80..112`: `PayloadDigest` (32-byte SHA-256 of payload)
//! - `112..116`: `PayloadType` (`u32`)
//! - `116..120`: `PayloadLength` (`u32`)
//! - `120..`:  `Payload` (`PayloadLength` bytes)

use anyhow::{Result, anyhow, bail};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub const HEADER_LENGTH: u32 = 116;
pub const MESSAGE_TYPE_LEN: usize = 32;
pub const FIXED_HEADER_BYTES: usize = 120;
pub const SCHEMA_VERSION_1: u32 = 1;

pub const FLAG_SYN: u64 = 1;
pub const FLAG_FIN: u64 = 2;

pub const MSG_TYPE_INPUT_STREAM_DATA: &str = "input_stream_data";
pub const MSG_TYPE_OUTPUT_STREAM_DATA: &str = "output_stream_data";
pub const MSG_TYPE_ACKNOWLEDGE: &str = "acknowledge";
pub const MSG_TYPE_CHANNEL_CLOSED: &str = "channel_closed";
pub const MSG_TYPE_START_PUBLICATION: &str = "start_publication";
pub const MSG_TYPE_PAUSE_PUBLICATION: &str = "pause_publication";

/// SSM `AgentMessage` payload types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum SsmPayloadType {
    Output = 1,
    Error = 2,
    Size = 3,
    Parameter = 4,
    HandshakeRequest = 5,
    HandshakeResponse = 6,
    HandshakeComplete = 7,
}

impl SsmPayloadType {
    pub fn from_u32(value: u32) -> Result<Self> {
        match value {
            1 => Ok(Self::Output),
            2 => Ok(Self::Error),
            3 => Ok(Self::Size),
            4 => Ok(Self::Parameter),
            5 => Ok(Self::HandshakeRequest),
            6 => Ok(Self::HandshakeResponse),
            7 => Ok(Self::HandshakeComplete),
            other => bail!("unknown SSM payload type {other}"),
        }
    }
}

/// Decoded or outbound SSM Session Manager binary WebSocket frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SsmMessage {
    pub message_type: String,
    pub schema_version: u32,
    pub created_date: u64,
    pub sequence_number: i64,
    pub flags: u64,
    pub message_id: Uuid,
    pub payload_type: SsmPayloadType,
    pub payload: Vec<u8>,
}

impl SsmMessage {
    pub fn new(
        message_type: impl Into<String>,
        sequence_number: i64,
        flags: u64,
        payload_type: SsmPayloadType,
        payload: Vec<u8>,
    ) -> Self {
        let created_date = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        Self {
            message_type: message_type.into(),
            schema_version: SCHEMA_VERSION_1,
            created_date,
            sequence_number,
            flags,
            message_id: Uuid::new_v4(),
            payload_type,
            payload,
        }
    }
}

/// Serialize an [`SsmMessage`] into its binary wire format with SHA-256 payload digest.
pub fn encode_ssm_message(msg: &SsmMessage) -> Result<Vec<u8>> {
    if !msg.message_type.is_ascii() {
        bail!("SSM message_type must be ASCII");
    }
    if msg.message_type.len() > MESSAGE_TYPE_LEN {
        bail!(
            "SSM message_type '{}' exceeds {MESSAGE_TYPE_LEN} bytes",
            msg.message_type
        );
    }
    let payload_len = u32::try_from(msg.payload.len())
        .map_err(|_| anyhow!("SSM payload exceeds u32::MAX bytes"))?;

    let mut digest = [0u8; 32];
    digest.copy_from_slice(&Sha256::digest(&msg.payload));

    let mut type_bytes = [b' '; MESSAGE_TYPE_LEN];
    type_bytes[..msg.message_type.len()].copy_from_slice(msg.message_type.as_bytes());

    let mut buf = Vec::with_capacity(FIXED_HEADER_BYTES + msg.payload.len());
    buf.extend_from_slice(&HEADER_LENGTH.to_be_bytes());
    buf.extend_from_slice(&type_bytes);
    buf.extend_from_slice(&msg.schema_version.to_be_bytes());
    buf.extend_from_slice(&msg.created_date.to_be_bytes());
    buf.extend_from_slice(&msg.sequence_number.to_be_bytes());
    buf.extend_from_slice(&msg.flags.to_be_bytes());
    buf.extend_from_slice(msg.message_id.as_bytes());
    buf.extend_from_slice(&digest);
    buf.extend_from_slice(&(msg.payload_type as u32).to_be_bytes());
    buf.extend_from_slice(&payload_len.to_be_bytes());
    buf.extend_from_slice(&msg.payload);
    Ok(buf)
}

/// Decode and SHA-256-verify a binary SSM `AgentMessage` WebSocket frame.
pub fn decode_ssm_message(bytes: &[u8]) -> Result<SsmMessage> {
    if bytes.len() < FIXED_HEADER_BYTES {
        bail!(
            "SSM frame too short: got {} bytes, expected at least {FIXED_HEADER_BYTES}",
            bytes.len()
        );
    }

    let header_len = read_u32_be(bytes, 0)?;
    if header_len != HEADER_LENGTH {
        bail!("unsupported SSM header length {header_len} (expected {HEADER_LENGTH})");
    }

    let message_type = std::str::from_utf8(&bytes[4..36])
        .map_err(|_| anyhow!("SSM message_type is not valid UTF-8"))?
        .trim_end_matches([' ', '\0'])
        .to_string();

    let schema_version = read_u32_be(bytes, 36)?;
    let created_date = read_u64_be(bytes, 40)?;
    let sequence_number = read_i64_be(bytes, 48)?;
    let flags = read_u64_be(bytes, 56)?;

    let mut id_bytes = [0u8; 16];
    id_bytes.copy_from_slice(&bytes[64..80]);
    let message_id = Uuid::from_bytes(id_bytes);

    let expected_digest = &bytes[80..112];
    let payload_type = SsmPayloadType::from_u32(read_u32_be(bytes, 112)?)?;
    let payload_len = read_u32_be(bytes, 116)? as usize;

    let expected_total = FIXED_HEADER_BYTES
        .checked_add(payload_len)
        .ok_or_else(|| anyhow!("SSM payload length overflow"))?;
    if bytes.len() < expected_total {
        bail!(
            "truncated SSM payload: got {} bytes, expected {expected_total}",
            bytes.len()
        );
    }

    let payload = bytes[FIXED_HEADER_BYTES..expected_total].to_vec();
    let actual_digest = Sha256::digest(&payload);
    if actual_digest.as_slice() != expected_digest {
        bail!("SSM payload SHA-256 digest mismatch");
    }

    Ok(SsmMessage {
        message_type,
        schema_version,
        created_date,
        sequence_number,
        flags,
        message_id,
        payload_type,
        payload,
    })
}

/// Encode an `acknowledge` control frame for a received [`SsmMessage`].
pub fn encode_ack(acked: &SsmMessage, is_sequential: bool) -> Result<Vec<u8>> {
    let body = serde_json::json!({
        "AcknowledgedMessageType": acked.message_type,
        "AcknowledgedMessageId": acked.message_id.to_string(),
        "AcknowledgedMessageSequenceNumber": acked.sequence_number,
        "IsSequentialMessage": is_sequential,
    });
    let payload = serde_json::to_vec(&body)?;
    let msg = SsmMessage::new(MSG_TYPE_ACKNOWLEDGE, 0, 0, SsmPayloadType::Output, payload);
    encode_ssm_message(&msg)
}

/// Encode a terminal resize frame (`SsmPayloadType::Size` JSON payload).
pub fn encode_terminal_size(cols: u16, rows: u16, sequence_number: i64) -> Result<Vec<u8>> {
    let payload = serde_json::to_vec(&serde_json::json!({
        "cols": cols,
        "rows": rows,
    }))?;
    let msg = SsmMessage::new(
        MSG_TYPE_INPUT_STREAM_DATA,
        sequence_number,
        0,
        SsmPayloadType::Size,
        payload,
    );
    encode_ssm_message(&msg)
}

fn read_u32_be(buf: &[u8], offset: usize) -> Result<u32> {
    let slice: [u8; 4] = buf
        .get(offset..offset + 4)
        .ok_or_else(|| anyhow!("SSM header truncated at offset {offset}"))?
        .try_into()
        .map_err(|_| anyhow!("invalid u32 slice at offset {offset}"))?;
    Ok(u32::from_be_bytes(slice))
}

fn read_u64_be(buf: &[u8], offset: usize) -> Result<u64> {
    let slice: [u8; 8] = buf
        .get(offset..offset + 8)
        .ok_or_else(|| anyhow!("SSM header truncated at offset {offset}"))?
        .try_into()
        .map_err(|_| anyhow!("invalid u64 slice at offset {offset}"))?;
    Ok(u64::from_be_bytes(slice))
}

fn read_i64_be(buf: &[u8], offset: usize) -> Result<i64> {
    let slice: [u8; 8] = buf
        .get(offset..offset + 8)
        .ok_or_else(|| anyhow!("SSM header truncated at offset {offset}"))?
        .try_into()
        .map_err(|_| anyhow!("invalid i64 slice at offset {offset}"))?;
    Ok(i64::from_be_bytes(slice))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_round_trip_preserves_all_fields() {
        let msg = SsmMessage {
            message_type: MSG_TYPE_OUTPUT_STREAM_DATA.to_string(),
            schema_version: SCHEMA_VERSION_1,
            created_date: 1_735_000_000_123,
            sequence_number: 42,
            flags: FLAG_SYN,
            message_id: Uuid::new_v4(),
            payload_type: SsmPayloadType::Output,
            payload: b"hello from ssm\r\n".to_vec(),
        };

        let wire = encode_ssm_message(&msg).expect("encode");
        assert_eq!(wire.len(), FIXED_HEADER_BYTES + msg.payload.len());
        assert_eq!(
            u32::from_be_bytes(wire[0..4].try_into().unwrap()),
            HEADER_LENGTH
        );

        let decoded = decode_ssm_message(&wire).expect("decode");
        assert_eq!(decoded, msg);
    }

    #[test]
    fn rejects_tampered_payload_digest() {
        let msg = SsmMessage::new(
            MSG_TYPE_INPUT_STREAM_DATA,
            7,
            0,
            SsmPayloadType::Output,
            b"ls -la\n".to_vec(),
        );
        let mut wire = encode_ssm_message(&msg).expect("encode");
        let last = wire.len() - 1;
        wire[last] ^= 0xFF;

        let err = decode_ssm_message(&wire).expect_err("tampered frame must fail");
        assert!(err.to_string().contains("digest mismatch"));
    }

    #[test]
    fn rejects_truncated_frame() {
        assert!(decode_ssm_message(&[0u8; 32]).is_err());
        let msg = SsmMessage::new(
            MSG_TYPE_OUTPUT_STREAM_DATA,
            1,
            0,
            SsmPayloadType::Output,
            b"abcdef".to_vec(),
        );
        let mut wire = encode_ssm_message(&msg).expect("encode");
        wire.pop();
        assert!(decode_ssm_message(&wire).is_err());
    }

    #[test]
    fn encodes_ack_and_terminal_size_frames() {
        let inbound = SsmMessage::new(
            MSG_TYPE_OUTPUT_STREAM_DATA,
            99,
            FLAG_FIN,
            SsmPayloadType::Output,
            b"ok".to_vec(),
        );
        let ack_wire = encode_ack(&inbound, true).expect("encode ack");
        let ack_decoded = decode_ssm_message(&ack_wire).expect("decode ack");
        assert_eq!(ack_decoded.message_type, MSG_TYPE_ACKNOWLEDGE);
        let ack_json: serde_json::Value =
            serde_json::from_slice(&ack_decoded.payload).expect("ack json");
        assert_eq!(
            ack_json["AcknowledgedMessageType"],
            MSG_TYPE_OUTPUT_STREAM_DATA
        );
        assert_eq!(
            ack_json["AcknowledgedMessageId"],
            inbound.message_id.to_string()
        );
        assert_eq!(ack_json["AcknowledgedMessageSequenceNumber"], 99);
        assert_eq!(ack_json["IsSequentialMessage"], true);

        let size_wire = encode_terminal_size(132, 43, 12).expect("encode size");
        let size_decoded = decode_ssm_message(&size_wire).expect("decode size");
        assert_eq!(size_decoded.message_type, MSG_TYPE_INPUT_STREAM_DATA);
        assert_eq!(size_decoded.sequence_number, 12);
        assert_eq!(size_decoded.payload_type, SsmPayloadType::Size);
        let size_json: serde_json::Value =
            serde_json::from_slice(&size_decoded.payload).expect("size json");
        assert_eq!(size_json["cols"], 132);
        assert_eq!(size_json["rows"], 43);
    }
}
