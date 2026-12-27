//! Hybrid post-quantum signatures (Ed25519 + ML-DSA-65 / FIPS 204) and
//! hash-chained audit verification.
//!
//! Verification is fail-closed: **both** the classical Ed25519 signature and
//! the post-quantum ML-DSA-65 signature must verify for a message to be accepted.

use anyhow::{Result, ensure};
use bssh_teams_proto::pqc::{HybridSignatureV2, MLDSA65_SIG_LEN, MLDSA65_VK_LEN, domain};
use bssh_teams_proto::wire::{Bytes, Fixed};
use ed25519_dalek::{
    Signer as EdSigner, SigningKey as EdSigningKey, VerifyingKey as EdVerifyingKey,
};
use ml_dsa::{
    EncodedVerifyingKey, Generate, MlDsa65, Signature as MlDsaSignature, Signer as MlSigner,
    SigningKey as MlSigningKey, Verifier as MlVerifier, VerifyingKey as MlVerifyingKey,
};
use rand::RngCore;
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use zeroize::Zeroizing;

/// Public verifying key bundle for hybrid Ed25519 + ML-DSA-65 signatures.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HybridVerifyingKey {
    /// Classical Ed25519 public key (32 bytes).
    pub ed25519: [u8; 32],
    /// Post-quantum ML-DSA-65 verifying key (1952 bytes).
    pub ml_dsa_65: Vec<u8>,
}

impl HybridVerifyingKey {
    /// Verify that **both** the Ed25519 and ML-DSA-65 signatures are valid for `msg`.
    ///
    /// Fails closed if either signature is malformed or invalid.
    pub fn verify(&self, msg: &[u8], sig: &HybridSignature) -> Result<()> {
        ensure!(
            self.ml_dsa_65.len() == MLDSA65_VK_LEN,
            "invalid ML-DSA-65 verifying key length: got {}, expected {MLDSA65_VK_LEN}",
            self.ml_dsa_65.len()
        );
        ensure!(
            sig.ml_dsa_65.len() == MLDSA65_SIG_LEN,
            "invalid ML-DSA-65 signature length: got {}, expected {MLDSA65_SIG_LEN}",
            sig.ml_dsa_65.len()
        );

        let ed_vk = EdVerifyingKey::from_bytes(&self.ed25519)
            .map_err(|_| anyhow::anyhow!("invalid Ed25519 verifying key"))?;
        let ed_sig = ed25519_dalek::Signature::from_bytes(&sig.ed25519);
        ed_vk
            .verify_strict(msg, &ed_sig)
            .map_err(|_| anyhow::anyhow!("Ed25519 signature verification failed"))?;

        let enc_vk = EncodedVerifyingKey::<MlDsa65>::try_from(self.ml_dsa_65.as_slice())
            .map_err(|_| anyhow::anyhow!("invalid ML-DSA-65 verifying key encoding"))?;
        let ml_vk = MlVerifyingKey::<MlDsa65>::decode(&enc_vk);
        let ml_sig = MlDsaSignature::<MlDsa65>::try_from(sig.ml_dsa_65.as_slice())
            .map_err(|_| anyhow::anyhow!("malformed ML-DSA-65 signature"))?;
        ml_vk
            .verify(msg, &ml_sig)
            .map_err(|_| anyhow::anyhow!("ML-DSA-65 signature verification failed"))?;

        Ok(())
    }
}

mod serde_array64 {
    use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

    pub fn serialize<S: Serializer>(bytes: &[u8; 64], s: S) -> Result<S::Ok, S::Error> {
        bytes.as_slice().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 64], D::Error> {
        let v = Vec::<u8>::deserialize(d)?;
        v.try_into()
            .map_err(|bad: Vec<u8>| de::Error::invalid_length(bad.len(), &"64 bytes"))
    }
}

/// Hybrid Ed25519 + ML-DSA-65 signature value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HybridSignature {
    /// Classical Ed25519 signature (64 bytes).
    #[serde(with = "serde_array64")]
    pub ed25519: [u8; 64],
    /// Post-quantum ML-DSA-65 signature (3309 bytes).
    pub ml_dsa_65: Vec<u8>,
}

impl HybridSignature {
    /// Convert into the `bssh-teams-proto` wire representation.
    pub fn to_proto(&self) -> HybridSignatureV2 {
        HybridSignatureV2 {
            ed25519: Fixed(self.ed25519),
            ml_dsa_65: Bytes(self.ml_dsa_65.clone()),
        }
    }

    /// Construct from a `bssh-teams-proto` wire signature after checking lengths.
    pub fn from_proto(proto: &HybridSignatureV2) -> Result<Self> {
        proto
            .validate_lengths()
            .map_err(|msg| anyhow::anyhow!("{msg}"))?;
        Ok(Self {
            ed25519: *proto.ed25519.as_bytes(),
            ml_dsa_65: proto.ml_dsa_65.0.clone(),
        })
    }
}

/// Signing keypair holding both Ed25519 and ML-DSA-65 private keys.
///
/// Both private keys are zeroized on drop.
pub struct HybridSigningKeypair {
    ed25519: EdSigningKey,
    ml_dsa_65: MlSigningKey<MlDsa65>,
}

impl fmt::Debug for HybridSigningKeypair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HybridSigningKeypair(<redacted>)")
    }
}

impl HybridSigningKeypair {
    /// Generate a fresh hybrid signing keypair using the OS CSPRNG.
    pub fn generate() -> Self {
        let mut ed_seed = Zeroizing::new([0u8; 32]);
        OsRng.fill_bytes(&mut ed_seed[..]);
        let ed25519 = EdSigningKey::from_bytes(&ed_seed);
        let ml_dsa_65 = MlSigningKey::<MlDsa65>::generate();
        Self { ed25519, ml_dsa_65 }
    }

    /// Export the corresponding public verifying key bundle.
    pub fn verifying_key(&self) -> HybridVerifyingKey {
        HybridVerifyingKey {
            ed25519: self.ed25519.verifying_key().to_bytes(),
            ml_dsa_65: self.ml_dsa_65.as_ref().encode().as_slice().to_vec(),
        }
    }

    /// Produce a hybrid Ed25519 + ML-DSA-65 signature over `msg`.
    pub fn sign(&self, msg: &[u8]) -> HybridSignature {
        let ed_sig = self.ed25519.sign(msg).to_bytes();
        let ml_sig = self.ml_dsa_65.sign(msg).encode().as_slice().to_vec();
        HybridSignature {
            ed25519: ed_sig,
            ml_dsa_65: ml_sig,
        }
    }
}

/// Genesis `prev_hash` for the first entry (`seq = 0`) in a PQC audit chain.
pub const AUDIT_GENESIS_HASH: [u8; 32] = [0u8; 32];

/// Hash-chained audit log entry signed with a hybrid Ed25519 + ML-DSA-65 key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainedAuditEntry {
    pub seq: u64,
    pub prev_hash: [u8; 32],
    pub payload: Vec<u8>,
    pub entry_hash: [u8; 32],
    pub signature: HybridSignature,
}

impl ChainedAuditEntry {
    /// Compute `SHA-256(domain::AUDIT ‖ seq_be64 ‖ prev_hash ‖ payload_len_be64 ‖ payload)`.
    pub fn compute_entry_hash(seq: u64, prev_hash: &[u8; 32], payload: &[u8]) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(domain::AUDIT);
        h.update(seq.to_be_bytes());
        h.update(prev_hash);
        h.update((payload.len() as u64).to_be_bytes());
        h.update(payload);
        h.finalize().into()
    }

    /// Create and hybrid-sign a new entry linked to `prev_hash`.
    pub fn sign_entry(
        kp: &HybridSigningKeypair,
        seq: u64,
        prev_hash: [u8; 32],
        payload: Vec<u8>,
    ) -> Self {
        let entry_hash = Self::compute_entry_hash(seq, &prev_hash, &payload);
        let signature = kp.sign(&entry_hash);
        Self {
            seq,
            prev_hash,
            payload,
            entry_hash,
            signature,
        }
    }
}

/// Verify continuity, hashes, and hybrid signatures across an audit chain.
///
/// An empty slice succeeds trivially. For non-empty chains, entry 0 must
/// reference [`AUDIT_GENESIS_HASH`], every subsequent entry must increment
/// `seq` by 1 and carry the previous entry's `entry_hash`, every `entry_hash`
/// must match its recomputed digest, and **both** Ed25519 and ML-DSA-65
/// signatures must verify.
pub fn verify_audit_chain(entries: &[ChainedAuditEntry], vk: &HybridVerifyingKey) -> Result<()> {
    let mut expected_prev = AUDIT_GENESIS_HASH;
    let mut expected_seq: Option<u64> = None;

    for (idx, entry) in entries.iter().enumerate() {
        if let Some(seq) = expected_seq {
            ensure!(
                entry.seq == seq,
                "audit chain seq gap at index {idx}: got {}, expected {seq}",
                entry.seq
            );
        }
        ensure!(
            entry.prev_hash == expected_prev,
            "audit chain broken prev_hash at index {idx} (seq {})",
            entry.seq
        );
        let recomputed =
            ChainedAuditEntry::compute_entry_hash(entry.seq, &entry.prev_hash, &entry.payload);
        ensure!(
            entry.entry_hash == recomputed,
            "audit chain hash mismatch at index {idx} (seq {})",
            entry.seq
        );
        vk.verify(&entry.entry_hash, &entry.signature)
            .map_err(|e| {
                anyhow::anyhow!(
                    "audit chain signature invalid at index {idx} (seq {}): {e}",
                    entry.seq
                )
            })?;

        expected_prev = entry.entry_hash;
        expected_seq = Some(
            entry
                .seq
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("audit chain sequence overflow at index {idx}"))?,
        );
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_chain(kp: &HybridSigningKeypair, n: usize) -> Vec<ChainedAuditEntry> {
        let mut chain = Vec::with_capacity(n);
        let mut prev = AUDIT_GENESIS_HASH;
        for seq in 0..n as u64 {
            let entry =
                ChainedAuditEntry::sign_entry(kp, seq, prev, format!("event-{seq}").into_bytes());
            prev = entry.entry_hash;
            chain.push(entry);
        }
        chain
    }

    #[test]
    fn valid_hybrid_chain_verifies_and_proto_converts() {
        let kp = HybridSigningKeypair::generate();
        let vk = kp.verifying_key();
        assert_eq!(vk.ml_dsa_65.len(), MLDSA65_VK_LEN);

        let chain = build_chain(&kp, 3);
        assert_eq!(chain[0].signature.ml_dsa_65.len(), MLDSA65_SIG_LEN);
        verify_audit_chain(&chain, &vk).unwrap();
        verify_audit_chain(&[], &vk).unwrap();

        let proto = chain[0].signature.to_proto();
        let round_trip = HybridSignature::from_proto(&proto).unwrap();
        assert_eq!(round_trip, chain[0].signature);
    }

    #[test]
    fn tampered_payload_fails_verification() {
        let kp = HybridSigningKeypair::generate();
        let vk = kp.verifying_key();
        let mut chain = build_chain(&kp, 2);
        chain[1].payload = b"evil-payload".to_vec();
        assert!(verify_audit_chain(&chain, &vk).is_err());
    }

    #[test]
    fn tampered_ml_dsa_signature_fails_even_when_ed25519_is_valid() {
        let kp = HybridSigningKeypair::generate();
        let vk = kp.verifying_key();
        let mut chain = build_chain(&kp, 2);
        chain[0].signature.ml_dsa_65[0] ^= 0xff;
        assert!(verify_audit_chain(&chain, &vk).is_err());
    }

    #[test]
    fn tampered_ed25519_signature_fails_even_when_ml_dsa_is_valid() {
        let kp = HybridSigningKeypair::generate();
        let vk = kp.verifying_key();
        let mut chain = build_chain(&kp, 2);
        chain[1].signature.ed25519[0] ^= 0xff;
        assert!(verify_audit_chain(&chain, &vk).is_err());
    }

    #[test]
    fn broken_prev_hash_fails_verification() {
        let kp = HybridSigningKeypair::generate();
        let vk = kp.verifying_key();
        let mut chain = build_chain(&kp, 3);
        // Re-sign entry 2 with a forged prev_hash so its own hash/signature are valid.
        let forged_prev = [0xaa; 32];
        chain[2] = ChainedAuditEntry::sign_entry(&kp, 2, forged_prev, b"event-2".to_vec());
        assert!(verify_audit_chain(&chain, &vk).is_err());
    }
}
