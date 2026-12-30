//! Post-quantum cryptography wire DTOs and deterministic byte layouts.
//!
//! This module contains zero cryptography — only shared wire contracts,
//! length validators, domain-separation tags, and canonical AAD/KDF layout
//! builders so client and server cannot drift apart.

use crate::wire::{Bytes, Nonce12, PublicKey32, Signature64};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Current binary envelope / wire version for hybrid PQC key wraps.
pub const HYBRID_WRAP_VERSION: u8 = 2;

/// Expected byte length of a FIPS 203 ML-KEM-768 ciphertext.
pub const MLKEM768_CT_LEN: usize = 1088;

/// Expected byte length of a FIPS 203 ML-KEM-768 encapsulation key.
pub const MLKEM768_EK_LEN: usize = 1184;

/// Expected byte length of a FIPS 204 ML-DSA-65 verifying key.
pub const MLDSA65_VK_LEN: usize = 1952;

/// Expected byte length of a FIPS 204 ML-DSA-65 signature.
pub const MLDSA65_SIG_LEN: usize = 3309;

/// Domain-separation tags for PQC v2 layouts.
///
/// Every tag is NUL-terminated so bytes prepared for one purpose can never
/// collide with another.
pub mod domain {
    pub const WRAP: &[u8] = b"bssh-pqc/v2/wrap\0";
    pub const AUDIT: &[u8] = b"bssh-pqc/v2/audit\0";
    pub const PAIR_OPS: &[u8] = b"bssh-pqc/v2/pair-ops\0";
}

/// HKDF-SHA256 `info` prefixes for PQC v2 key derivation.
pub mod kdf {
    pub const WRAP_INFO_PREFIX: &[u8] = b"bssh-pqc-v2-wrap";
}

/// Hybrid post-quantum cryptographic suite identifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum PqcSuite {
    /// Hybrid key encapsulation: ML-KEM-768 (FIPS 203) + X25519.
    MlKem768X25519 = 1,
    /// Hybrid signature: ML-DSA-65 (FIPS 204) + Ed25519.
    MlDsa65Ed25519 = 2,
}

impl PqcSuite {
    /// Numeric wire identifier for this suite.
    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    /// Decode a suite from its numeric wire identifier.
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::MlKem768X25519),
            2 => Some(Self::MlDsa65Ed25519),
            _ => None,
        }
    }
}

/// Hybrid ML-KEM-768 + X25519 wrapped key envelope (v2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HybridWrappedKeyV2 {
    /// Protocol version — must be [`HYBRID_WRAP_VERSION`] (`2`).
    pub version: u8,
    /// Suite identifier — must be `PqcSuite::MlKem768X25519 as u8` (`1`).
    pub suite: u8,
    /// Team identifier bound into both the KDF `info` and AEAD AAD.
    pub team_id: Uuid,
    /// Monotonic key rotation epoch bound into both KDF `info` and AEAD AAD.
    pub epoch: u64,
    /// Sender's ephemeral X25519 public key (32 bytes).
    pub x25519_ephemeral_pk: PublicKey32,
    /// ML-KEM-768 ciphertext (1088 bytes).
    #[serde(deserialize_with = "crate::wire::deserialize_exact_bytes::<_, MLKEM768_CT_LEN>")]
    pub mlkem768_ciphertext: Bytes,
    /// AES-256-GCM nonce (12 bytes).
    pub nonce: Nonce12,
    /// AES-256-GCM ciphertext including the 16-byte authentication tag.
    pub ciphertext: Bytes,
}

impl HybridWrappedKeyV2 {
    /// Validate version, suite identifier, and fixed component byte lengths.
    pub fn validate_lengths(&self) -> Result<(), &'static str> {
        if self.version != HYBRID_WRAP_VERSION {
            return Err("unsupported hybrid wrapped key version (expected 2)");
        }
        if self.suite != PqcSuite::MlKem768X25519.as_u8() {
            return Err("unsupported hybrid wrapped key suite (expected MlKem768X25519 = 1)");
        }
        if self.mlkem768_ciphertext.0.len() != MLKEM768_CT_LEN {
            return Err("invalid ML-KEM-768 ciphertext length (expected 1088 bytes)");
        }
        if self.ciphertext.0.len() < 16 {
            return Err("hybrid wrapped key ciphertext too short (missing GCM tag)");
        }
        Ok(())
    }
}

/// Hybrid Ed25519 + ML-DSA-65 signature (v2).
///
/// Verifiers must require both components to validate (fail-closed).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HybridSignatureV2 {
    /// Classical Ed25519 signature (64 bytes).
    pub ed25519: Signature64,
    /// Post-quantum ML-DSA-65 signature (3309 bytes).
    #[serde(deserialize_with = "crate::wire::deserialize_exact_bytes::<_, MLDSA65_SIG_LEN>")]
    pub ml_dsa_65: Bytes,
}

impl HybridSignatureV2 {
    /// Validate that the ML-DSA-65 signature has the exact FIPS 204 byte length.
    pub fn validate_lengths(&self) -> Result<(), &'static str> {
        if self.ml_dsa_65.0.len() != MLDSA65_SIG_LEN {
            return Err("invalid ML-DSA-65 signature length (expected 3309 bytes)");
        }
        Ok(())
    }
}

/// Frame kinds carried in an end-to-end encrypted Pair-Ops room.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum PairOpsFrameKind {
    PtyOutput = 1,
    PtyResize = 2,
    PeerInput = 3,
    GrantInput = 4,
    RevokeInput = 5,
    Heartbeat = 6,
}

impl PairOpsFrameKind {
    /// Stable single-byte tag included in canonical AAD layouts.
    pub const fn tag(self) -> u8 {
        self as u8
    }
}

/// Encrypted Pair-Ops relay frame (v1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairOpsFrameV1 {
    pub room_id: Uuid,
    pub sender_device_id: Uuid,
    pub seq: u64,
    pub kind: PairOpsFrameKind,
    pub nonce: Nonce12,
    pub ciphertext: Bytes,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<HybridSignatureV2>,
}

/// Canonical AEAD associated data for hybrid wrapped key v2:
/// `WRAP ‖ team_id (16) ‖ epoch_be64 (8) ‖ x25519_ephemeral_pk (32) ‖ mlkem768_ct`.
pub fn pqc_wrap_aad(
    team_id: Uuid,
    epoch: u64,
    x25519_ephemeral_pk: &PublicKey32,
    mlkem768_ciphertext: &[u8],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(domain::WRAP.len() + 16 + 8 + 32 + mlkem768_ciphertext.len());
    out.extend_from_slice(domain::WRAP);
    out.extend_from_slice(team_id.as_bytes());
    out.extend_from_slice(&epoch.to_be_bytes());
    out.extend_from_slice(x25519_ephemeral_pk.as_bytes());
    out.extend_from_slice(mlkem768_ciphertext);
    out
}

/// Byte length of [`pqc_wrap_kdf_info_bytes`].
pub const PQC_WRAP_KDF_INFO_LEN: usize = kdf::WRAP_INFO_PREFIX.len() + 16 + 8;

/// Stack-allocated canonical HKDF-SHA256 `info` parameter for hybrid wrapped key v2:
/// `"bssh-pqc-v2-wrap" ‖ team_id (16) ‖ epoch_le64 (8)`.
pub fn pqc_wrap_kdf_info_bytes(team_id: Uuid, epoch: u64) -> [u8; PQC_WRAP_KDF_INFO_LEN] {
    let mut out = [0u8; PQC_WRAP_KDF_INFO_LEN];
    let prefix_len = kdf::WRAP_INFO_PREFIX.len();
    out[..prefix_len].copy_from_slice(kdf::WRAP_INFO_PREFIX);
    out[prefix_len..prefix_len + 16].copy_from_slice(team_id.as_bytes());
    out[prefix_len + 16..].copy_from_slice(&epoch.to_le_bytes());
    out
}

/// Canonical HKDF-SHA256 `info` parameter for hybrid wrapped key v2:
/// `"bssh-pqc-v2-wrap" ‖ team_id (16) ‖ epoch_le64 (8)`.
pub fn pqc_wrap_kdf_info(team_id: Uuid, epoch: u64) -> Vec<u8> {
    pqc_wrap_kdf_info_bytes(team_id, epoch).to_vec()
}

/// Byte length of [`pair_ops_frame_aad_bytes`].
pub const PAIR_OPS_FRAME_AAD_LEN: usize = domain::PAIR_OPS.len() + 16 + 16 + 8 + 1;

/// Stack-allocated canonical AEAD associated data for a Pair-Ops relay frame:
/// `PAIR_OPS ‖ room_id (16) ‖ sender_device_id (16) ‖ seq_be64 (8) ‖ kind_tag (1)`.
pub fn pair_ops_frame_aad_bytes(
    room_id: Uuid,
    sender_device_id: Uuid,
    seq: u64,
    kind: PairOpsFrameKind,
) -> [u8; PAIR_OPS_FRAME_AAD_LEN] {
    let mut out = [0u8; PAIR_OPS_FRAME_AAD_LEN];
    let dom = domain::PAIR_OPS.len();
    out[..dom].copy_from_slice(domain::PAIR_OPS);
    out[dom..dom + 16].copy_from_slice(room_id.as_bytes());
    out[dom + 16..dom + 32].copy_from_slice(sender_device_id.as_bytes());
    out[dom + 32..dom + 40].copy_from_slice(&seq.to_be_bytes());
    out[dom + 40] = kind.tag();
    out
}

/// Canonical AEAD associated data for a Pair-Ops relay frame:
/// `PAIR_OPS ‖ room_id (16) ‖ sender_device_id (16) ‖ seq_be64 (8) ‖ kind_tag (1)`.
pub fn pair_ops_frame_aad(
    room_id: Uuid,
    sender_device_id: Uuid,
    seq: u64,
    kind: PairOpsFrameKind,
) -> Vec<u8> {
    pair_ops_frame_aad_bytes(room_id, sender_device_id, seq, kind).to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::Fixed;

    fn id(b: u8) -> Uuid {
        Uuid::from_bytes([b; 16])
    }

    #[test]
    fn domains_are_prefix_free_and_distinct() {
        let all = [domain::WRAP, domain::AUDIT, domain::PAIR_OPS];
        for (i, a) in all.iter().enumerate() {
            assert!(a.ends_with(&[0]));
            for b in &all[i + 1..] {
                assert!(!a.starts_with(b) && !b.starts_with(a));
            }
        }
    }

    #[test]
    fn suite_round_trips() {
        assert_eq!(PqcSuite::from_u8(1), Some(PqcSuite::MlKem768X25519));
        assert_eq!(PqcSuite::from_u8(2), Some(PqcSuite::MlDsa65Ed25519));
        assert_eq!(PqcSuite::from_u8(0), None);
        assert_eq!(PqcSuite::from_u8(99), None);
        assert_eq!(PqcSuite::MlKem768X25519.as_u8(), 1);
        assert_eq!(PqcSuite::MlDsa65Ed25519.as_u8(), 2);
    }

    #[test]
    fn hybrid_wrapped_key_validates_lengths() {
        let valid = HybridWrappedKeyV2 {
            version: HYBRID_WRAP_VERSION,
            suite: PqcSuite::MlKem768X25519.as_u8(),
            team_id: id(1),
            epoch: 7,
            x25519_ephemeral_pk: Fixed([2; 32]),
            mlkem768_ciphertext: Bytes(vec![3; MLKEM768_CT_LEN]),
            nonce: Fixed([4; 12]),
            ciphertext: Bytes(vec![5; 48]),
        };
        assert!(valid.validate_lengths().is_ok());

        let mut bad_ver = valid.clone();
        bad_ver.version = 1;
        assert!(bad_ver.validate_lengths().is_err());

        let mut bad_suite = valid.clone();
        bad_suite.suite = 2;
        assert!(bad_suite.validate_lengths().is_err());

        let mut bad_ct = valid.clone();
        bad_ct.mlkem768_ciphertext = Bytes(vec![3; MLKEM768_CT_LEN - 1]);
        assert!(bad_ct.validate_lengths().is_err());

        let mut short_aead = valid;
        short_aead.ciphertext = Bytes(vec![5; 15]);
        assert!(short_aead.validate_lengths().is_err());
    }

    #[test]
    fn hybrid_signature_validates_lengths() {
        let sig = HybridSignatureV2 {
            ed25519: Fixed([7; 64]),
            ml_dsa_65: Bytes(vec![8; MLDSA65_SIG_LEN]),
        };
        assert!(sig.validate_lengths().is_ok());

        let bad = HybridSignatureV2 {
            ed25519: Fixed([7; 64]),
            ml_dsa_65: Bytes(vec![8; MLDSA65_SIG_LEN + 1]),
        };
        assert!(bad.validate_lengths().is_err());
    }

    #[test]
    fn layouts_bind_all_fields() {
        let eph = Fixed([0x11; 32]);
        let kem_ct = [0x22; 16];
        let aad = pqc_wrap_aad(id(1), 5, &eph, &kem_ct);
        assert!(aad.starts_with(domain::WRAP));
        assert_ne!(aad, pqc_wrap_aad(id(2), 5, &eph, &kem_ct));
        assert_ne!(aad, pqc_wrap_aad(id(1), 6, &eph, &kem_ct));
        assert_ne!(aad, pqc_wrap_aad(id(1), 5, &Fixed([0x12; 32]), &kem_ct));
        assert_ne!(aad, pqc_wrap_aad(id(1), 5, &eph, &[0x23; 16]));

        let info = pqc_wrap_kdf_info(id(1), 0x0102_0304_0506_0708);
        assert!(info.starts_with(b"bssh-pqc-v2-wrap"));
        assert!(info.ends_with(&0x0102_0304_0506_0708u64.to_le_bytes()));
        assert_ne!(info, pqc_wrap_kdf_info(id(2), 0x0102_0304_0506_0708));

        let f_aad = pair_ops_frame_aad(id(3), id(4), 9, PairOpsFrameKind::PeerInput);
        assert!(f_aad.starts_with(domain::PAIR_OPS));
        assert_ne!(
            f_aad,
            pair_ops_frame_aad(id(3), id(4), 10, PairOpsFrameKind::PeerInput)
        );
        assert_ne!(
            f_aad,
            pair_ops_frame_aad(id(3), id(4), 9, PairOpsFrameKind::GrantInput)
        );
    }

    #[test]
    fn pair_ops_frame_json_round_trips() {
        let frame = PairOpsFrameV1 {
            room_id: id(10),
            sender_device_id: id(11),
            seq: 42,
            kind: PairOpsFrameKind::PtyOutput,
            nonce: Fixed([1; 12]),
            ciphertext: Bytes(b"secret-pty".to_vec()),
            signature: None,
        };
        let json = serde_json::to_string(&frame).unwrap();
        let back: PairOpsFrameV1 = serde_json::from_str(&json).unwrap();
        assert_eq!(frame, back);
    }

    #[test]
    fn fixed_size_pqc_fields_round_trip_and_reject_oversized_base64() {
        let wrap = HybridWrappedKeyV2 {
            version: HYBRID_WRAP_VERSION,
            suite: PqcSuite::MlKem768X25519.as_u8(),
            team_id: id(1),
            epoch: 9,
            x25519_ephemeral_pk: Fixed([2; 32]),
            mlkem768_ciphertext: Bytes(vec![3; MLKEM768_CT_LEN]),
            nonce: Fixed([4; 12]),
            ciphertext: Bytes(vec![5; 48]),
        };
        let json = serde_json::to_string(&wrap).unwrap();
        let back: HybridWrappedKeyV2 = serde_json::from_str(&json).unwrap();
        assert_eq!(wrap, back);

        // Oversized base64 string for mlkem768_ciphertext is rejected before decoding/allocating.
        let mut oversized = wrap.clone();
        oversized.mlkem768_ciphertext = Bytes(vec![0xaa; MLKEM768_CT_LEN * 8]);
        let bad_json = serde_json::to_string(&oversized).unwrap();
        assert!(serde_json::from_str::<HybridWrappedKeyV2>(&bad_json).is_err());

        // Off-by-one byte that shares the same padded base64 char count (1089 vs 1088 -> both 1452 chars).
        let mut one_over = wrap;
        one_over.mlkem768_ciphertext = Bytes(vec![0xbb; MLKEM768_CT_LEN + 1]);
        let one_over_json = serde_json::to_string(&one_over).unwrap();
        assert!(serde_json::from_str::<HybridWrappedKeyV2>(&one_over_json).is_err());

        let sig = HybridSignatureV2 {
            ed25519: Fixed([7; 64]),
            ml_dsa_65: Bytes(vec![8; MLDSA65_SIG_LEN]),
        };
        let sig_json = serde_json::to_string(&sig).unwrap();
        assert_eq!(
            serde_json::from_str::<HybridSignatureV2>(&sig_json).unwrap(),
            sig
        );

        let huge_sig_json = format!(
            r#"{{"ed25519":{},"ml_dsa_65":"{}"}}"#,
            serde_json::to_string(&Fixed([7u8; 64])).unwrap(),
            "A".repeat(64 * 1024),
        );
        assert!(serde_json::from_str::<HybridSignatureV2>(&huge_sig_json).is_err());
    }

    #[test]
    fn stack_array_pqc_layouts_match_vec_helpers() {
        let info = pqc_wrap_kdf_info_bytes(id(1), 42);
        assert_eq!(info.as_slice(), pqc_wrap_kdf_info(id(1), 42).as_slice());

        let aad = pair_ops_frame_aad_bytes(id(3), id(4), 9, PairOpsFrameKind::PeerInput);
        assert_eq!(
            aad.as_slice(),
            pair_ops_frame_aad(id(3), id(4), 9, PairOpsFrameKind::PeerInput).as_slice()
        );
    }
}
