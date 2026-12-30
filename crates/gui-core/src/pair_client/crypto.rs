//! E2E cryptographic framing and hybrid ML-KEM-768 + X25519 room-key wrapping
//! for the Pair Ops blind relay client.

use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use anyhow::{Context, Result, anyhow, ensure};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use bayesian_ssh::services::pqc::envelope::{
    HybridRecipientKeypair, HybridRecipientPublicKey, unwrap_key_v2, wrap_key_v2,
};
use chrono::{DateTime, Utc};
use rand::RngCore;
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

const NONCE_LEN: usize = 12;
const GCM_TAG_LEN: usize = 16;

/// Domain-separated namespace UUID and epoch for Pair Ops v2 room-key envelopes.
const PAIR_ROOM_WRAP_NS: Uuid = Uuid::from_u128(0x6273_7368_7061_6972_726f_6f6d_7632_0001);
const PAIR_ROOM_WRAP_EPOCH: u64 = 1;

/// Encrypted payload exchanged between Pair Ops participants over the blind relay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PairWireMessage {
    TerminalOutput {
        data: Vec<u8>,
    },
    PeerInput {
        device_id: Uuid,
        data: Vec<u8>,
    },
    GrantInput {
        device_id: Uuid,
        expires_at: DateTime<Utc>,
    },
    RevokeAllInput,
    PeerJoined {
        device_id: Uuid,
        display_name: String,
        verified_pqc: bool,
    },
}

/// Constructs a reusable AES-256-GCM cipher for a Pair Ops room session.
pub(super) fn new_wire_cipher(key: &[u8; 32]) -> Result<Aes256Gcm> {
    Aes256Gcm::new_from_slice(key).map_err(|e| anyhow!("invalid AES-256-GCM room key: {e}"))
}

/// Encrypts `msg` using a pre-constructed AES-256-GCM cipher into `[nonce: 12][ciphertext+tag]`.
pub(super) fn seal_wire_message_with_cipher(
    cipher: &Aes256Gcm,
    msg: &PairWireMessage,
) -> Result<Vec<u8>> {
    let plaintext = serde_json::to_vec(msg).context("failed to serialize PairWireMessage")?;
    let mut nonce_bytes = [0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut nonce_bytes);
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce_bytes), plaintext.as_slice())
        .map_err(|e| anyhow!("pair wire frame encryption failed: {e}"))?;

    let mut frame = Vec::with_capacity(NONCE_LEN + ciphertext.len());
    frame.extend_from_slice(&nonce_bytes);
    frame.extend_from_slice(&ciphertext);
    Ok(frame)
}

/// Decrypts and authenticates `[nonce: 12][ciphertext+tag]` using a pre-constructed AES-256-GCM cipher.
pub(super) fn open_wire_message_with_cipher(
    cipher: &Aes256Gcm,
    frame: &[u8],
) -> Result<PairWireMessage> {
    ensure!(
        frame.len() >= NONCE_LEN + GCM_TAG_LEN,
        "pair wire frame too short ({} bytes)",
        frame.len()
    );
    let plaintext = cipher
        .decrypt(Nonce::from_slice(&frame[..NONCE_LEN]), &frame[NONCE_LEN..])
        .map_err(|_| anyhow!("pair wire frame authentication failed"))?;
    serde_json::from_slice(&plaintext).context("failed to deserialize PairWireMessage")
}

/// Encrypts `msg` into `[nonce: 12][aes256gcm_ciphertext_and_tag]`.
pub fn seal_wire_message(key: &[u8; 32], msg: &PairWireMessage) -> Result<Vec<u8>> {
    let cipher = new_wire_cipher(key)?;
    seal_wire_message_with_cipher(&cipher, msg)
}

/// Decrypts and authenticates `[nonce: 12][aes256gcm_ciphertext_and_tag]` into a [`PairWireMessage`].
pub fn open_wire_message(key: &[u8; 32], frame: &[u8]) -> Result<PairWireMessage> {
    let cipher = new_wire_cipher(key)?;
    open_wire_message_with_cipher(&cipher, frame)
}

/// Wraps a 32-byte room key for `recipient` using a hybrid ML-KEM-768 + X25519 v2 envelope,
/// returning standard base64 text for the relay room metadata.
pub fn wrap_room_key_for_peer(
    room_key: &[u8; 32],
    recipient: &HybridRecipientPublicKey,
) -> Result<String> {
    let envelope = wrap_key_v2(recipient, PAIR_ROOM_WRAP_NS, PAIR_ROOM_WRAP_EPOCH, room_key)?;
    Ok(B64.encode(envelope))
}

/// Base64-decodes and unwraps a v2 hybrid ML-KEM-768 + X25519 room-key envelope.
pub fn unwrap_room_key_from_b64(
    envelope_b64: &str,
    keypair: &HybridRecipientKeypair,
) -> Result<Zeroizing<[u8; 32]>> {
    let raw = B64
        .decode(envelope_b64.trim())
        .context("invalid base64 in wrapped room key envelope")?;
    let unwrapped = unwrap_key_v2(keypair, PAIR_ROOM_WRAP_NS, PAIR_ROOM_WRAP_EPOCH, &raw)?;
    ensure!(
        unwrapped.len() == 32,
        "unwrapped room key has unexpected length: {}",
        unwrapped.len()
    );
    let mut key = Zeroizing::new([0u8; 32]);
    key.copy_from_slice(unwrapped.as_slice());
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_message_seal_open_roundtrip_and_tamper_rejection() {
        let mut key = [0u8; 32];
        OsRng.fill_bytes(&mut key);
        let msg = PairWireMessage::TerminalOutput {
            data: b"kubectl get pods -n prod\n".to_vec(),
        };
        let mut frame = seal_wire_message(&key, &msg).expect("seal ok");
        let opened = open_wire_message(&key, &frame).expect("open ok");
        assert_eq!(opened, msg);

        let last = frame.len() - 1;
        frame[last] ^= 0x5A;
        assert!(open_wire_message(&key, &frame).is_err());

        let wrong_key = [0x11u8; 32];
        let fresh = seal_wire_message(&key, &PairWireMessage::RevokeAllInput).expect("seal");
        assert!(open_wire_message(&wrong_key, &fresh).is_err());
    }

    #[test]
    fn room_key_mlkem768_x25519_wrap_unwrap_roundtrip() {
        let kp = HybridRecipientKeypair::generate();
        let other_kp = HybridRecipientKeypair::generate();
        let mut room_key = [0u8; 32];
        OsRng.fill_bytes(&mut room_key);

        let wrapped_b64 = wrap_room_key_for_peer(&room_key, &kp.public_key()).expect("wrap ok");
        let unwrapped = unwrap_room_key_from_b64(&wrapped_b64, &kp).expect("unwrap ok");
        assert_eq!(*unwrapped, room_key);
        assert!(unwrap_room_key_from_b64(&wrapped_b64, &other_kp).is_err());
    }
}
