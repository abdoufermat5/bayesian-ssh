//! Hybrid post-quantum key wrapping using ML-KEM-768 (FIPS 203) + X25519.
//!
//! Binary envelope v2 wire layout:
//! ```text
//! [version: 0x02][suite: 0x01][x25519_eph_pk: 32][mlkem768_ct: 1088][nonce: 12][aes256gcm_ct: ..]
//! ```
//!
//! Shared secret derivation:
//! ```text
//! shared_secret = HKDF-SHA256(
//!     salt = Some(x25519_eph_pk || recipient_x25519_pk),
//!     ikm  = ss_mlkem768 || ss_x25519,
//!     info = "bssh-pqc-v2-wrap" || team_id || epoch_le64,
//! )
//! ```
//!
//! Legacy envelope v1 (classical X25519-only, supported only for unwrapping
//! via [`unwrap_key_compat`]):
//! ```text
//! [version: 0x01][x25519_eph_pk: 32][nonce: 12][aes256gcm_ct: ..]
//! ```

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, Key, KeyInit, Nonce};
use anyhow::{Context, Result, bail, ensure};
use bssh_teams_proto::pqc::{
    HYBRID_WRAP_VERSION, MLKEM768_CT_LEN, MLKEM768_EK_LEN, PqcSuite, pqc_wrap_aad,
    pqc_wrap_kdf_info,
};
use bssh_teams_proto::wire::Fixed;
use hkdf::Hkdf;
use ml_kem::{
    Decapsulate, DecapsulationKey, Encapsulate, EncapsulationKey, Kem, KeyExport, MlKem768,
};
use rand::RngCore;
use rand::rngs::OsRng;
use sha2::Sha256;
use std::fmt;
use uuid::Uuid;
use x25519_dalek::{EphemeralSecret, PublicKey as X25519PublicKey, StaticSecret};
use zeroize::Zeroizing;

/// Version byte for legacy classical X25519-only envelopes.
pub const ENVELOPE_VERSION_V1: u8 = 0x01;
/// Version byte for hybrid ML-KEM-768 + X25519 envelopes.
pub const ENVELOPE_VERSION_V2: u8 = HYBRID_WRAP_VERSION;
/// Suite identifier for ML-KEM-768 + X25519.
pub const SUITE_MLKEM768_X25519: u8 = PqcSuite::MlKem768X25519.as_u8();

/// Fixed header lengths preceding the AES-256-GCM ciphertext (+ 16-byte tag).
pub const V1_HEADER_LEN: usize = 1 + 32 + 12;
pub const V2_HEADER_LEN: usize = 1 + 1 + 32 + MLKEM768_CT_LEN + 12;
const GCM_TAG_LEN: usize = 16;

const V1_DOMAIN_TAG: &[u8] = b"bssh-pqc/v1/wrap\0";
const V1_KDF_INFO_PREFIX: &[u8] = b"bssh-pqc-v1-wrap";

/// Detected envelope version from the leading wire byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnvelopeVersion {
    /// Legacy classical X25519-only key wrap (`0x01`).
    V1Classical,
    /// Hybrid ML-KEM-768 + X25519 key wrap (`0x02`).
    V2Hybrid,
}

/// Public key bundle required to wrap keys to a hybrid recipient.
#[derive(Clone)]
pub struct HybridRecipientPublicKey {
    x25519: [u8; 32],
    ml_kem_ek: EncapsulationKey<MlKem768>,
}

impl fmt::Debug for HybridRecipientPublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HybridRecipientPublicKey")
            .field("x25519_len", &self.x25519.len())
            .field("ml_kem_ek_len", &MLKEM768_EK_LEN)
            .finish()
    }
}

impl HybridRecipientPublicKey {
    /// Parse a recipient public key bundle from raw X25519 (32 B) and
    /// ML-KEM-768 encapsulation key (1184 B) bytes.
    pub fn from_bytes(x25519: [u8; 32], ml_kem_ek_bytes: &[u8]) -> Result<Self> {
        ensure!(
            ml_kem_ek_bytes.len() == MLKEM768_EK_LEN,
            "invalid ML-KEM-768 encapsulation key length: got {}, expected {MLKEM768_EK_LEN}",
            ml_kem_ek_bytes.len()
        );
        let arr = ml_kem::array::Array::try_from(ml_kem_ek_bytes)
            .map_err(|_| anyhow::anyhow!("failed to convert ML-KEM-768 encapsulation key bytes"))?;
        let ml_kem_ek = EncapsulationKey::<MlKem768>::new(&arr)
            .map_err(|_| anyhow::anyhow!("invalid ML-KEM-768 encapsulation key"))?;
        Ok(Self { x25519, ml_kem_ek })
    }

    /// Raw 32-byte X25519 public key.
    pub fn x25519_bytes(&self) -> [u8; 32] {
        self.x25519
    }

    /// Raw 1184-byte ML-KEM-768 encapsulation key.
    pub fn ml_kem_ek_bytes(&self) -> Vec<u8> {
        self.ml_kem_ek.to_bytes().as_slice().to_vec()
    }
}

/// Recipient private keypair holding X25519 and ML-KEM-768 secrets.
///
/// Both secrets are zeroized on drop.
pub struct HybridRecipientKeypair {
    x25519: StaticSecret,
    ml_kem_dk: DecapsulationKey<MlKem768>,
}

impl fmt::Debug for HybridRecipientKeypair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HybridRecipientKeypair(<redacted>)")
    }
}

impl HybridRecipientKeypair {
    /// Generate a fresh hybrid recipient keypair using the OS CSPRNG.
    pub fn generate() -> Self {
        let mut x_bytes = Zeroizing::new([0u8; 32]);
        OsRng.fill_bytes(&mut x_bytes[..]);
        let x25519 = StaticSecret::from(*x_bytes);
        let (ml_kem_dk, _ml_kem_ek) = MlKem768::generate_keypair();
        Self { x25519, ml_kem_dk }
    }

    /// Derive the corresponding public key bundle.
    pub fn public_key(&self) -> HybridRecipientPublicKey {
        let x_pub = X25519PublicKey::from(&self.x25519).to_bytes();
        HybridRecipientPublicKey {
            x25519: x_pub,
            ml_kem_ek: self.ml_kem_dk.encapsulation_key().clone(),
        }
    }

    /// Access the classical X25519 public key bytes.
    pub fn x25519_public_bytes(&self) -> [u8; 32] {
        X25519PublicKey::from(&self.x25519).to_bytes()
    }
}

/// Inspect the leading version byte of a binary wrapped-key envelope.
pub fn detect_envelope_version(envelope: &[u8]) -> Result<EnvelopeVersion> {
    match envelope.first().copied() {
        Some(ENVELOPE_VERSION_V1) => Ok(EnvelopeVersion::V1Classical),
        Some(ENVELOPE_VERSION_V2) => Ok(EnvelopeVersion::V2Hybrid),
        Some(other) => bail!("unsupported key envelope version: 0x{other:02x}"),
        None => bail!("empty key envelope"),
    }
}

fn derive_v2_kek(
    x25519_eph_pk: &[u8; 32],
    recipient_x25519_pk: &[u8; 32],
    ss_mlkem: &[u8; 32],
    ss_x25519: &[u8; 32],
    team_id: Uuid,
    epoch: u64,
) -> Result<Zeroizing<[u8; 32]>> {
    let mut salt = [0u8; 64];
    salt[..32].copy_from_slice(x25519_eph_pk);
    salt[32..].copy_from_slice(recipient_x25519_pk);

    let mut ikm = Zeroizing::new([0u8; 64]);
    ikm[..32].copy_from_slice(ss_mlkem);
    ikm[32..].copy_from_slice(ss_x25519);

    let info = pqc_wrap_kdf_info(team_id, epoch);
    let hk = Hkdf::<Sha256>::new(Some(&salt), &ikm[..]);
    let mut kek = Zeroizing::new([0u8; 32]);
    hk.expand(&info, &mut kek[..])
        .map_err(|_| anyhow::anyhow!("HKDF-SHA256 expand failed for hybrid key wrap"))?;
    Ok(kek)
}

fn derive_v1_kek(
    x25519_eph_pk: &[u8; 32],
    recipient_x25519_pk: &[u8; 32],
    ss_x25519: &[u8; 32],
    team_id: Uuid,
    epoch: u64,
) -> Result<Zeroizing<[u8; 32]>> {
    let mut salt = [0u8; 64];
    salt[..32].copy_from_slice(x25519_eph_pk);
    salt[32..].copy_from_slice(recipient_x25519_pk);

    let mut info = Vec::with_capacity(V1_KDF_INFO_PREFIX.len() + 16 + 8);
    info.extend_from_slice(V1_KDF_INFO_PREFIX);
    info.extend_from_slice(team_id.as_bytes());
    info.extend_from_slice(&epoch.to_le_bytes());

    let hk = Hkdf::<Sha256>::new(Some(&salt), ss_x25519);
    let mut kek = Zeroizing::new([0u8; 32]);
    hk.expand(&info, &mut kek[..])
        .map_err(|_| anyhow::anyhow!("HKDF-SHA256 expand failed for v1 key wrap"))?;
    Ok(kek)
}

fn v1_wrap_aad(team_id: Uuid, epoch: u64, x25519_eph_pk: &[u8; 32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(V1_DOMAIN_TAG.len() + 16 + 8 + 32);
    out.extend_from_slice(V1_DOMAIN_TAG);
    out.extend_from_slice(team_id.as_bytes());
    out.extend_from_slice(&epoch.to_be_bytes());
    out.extend_from_slice(x25519_eph_pk);
    out
}

/// Wrap `key_material` using hybrid ML-KEM-768 + X25519 and AES-256-GCM (envelope v2).
pub fn wrap_key_v2(
    recipient: &HybridRecipientPublicKey,
    team_id: Uuid,
    epoch: u64,
    key_material: &[u8],
) -> Result<Vec<u8>> {
    let eph = EphemeralSecret::random_from_rng(OsRng);
    let eph_pk = X25519PublicKey::from(&eph).to_bytes();
    let recipient_x_pk = X25519PublicKey::from(recipient.x25519);
    let x_shared = eph.diffie_hellman(&recipient_x_pk);
    ensure!(
        x_shared.was_contributory(),
        "X25519 key agreement produced a low-order shared secret"
    );

    let (mlkem_ct, mlkem_ss) = recipient.ml_kem_ek.encapsulate();
    let mut ss_mlkem = Zeroizing::new([0u8; 32]);
    ss_mlkem.copy_from_slice(mlkem_ss.as_slice());

    let kek = derive_v2_kek(
        &eph_pk,
        &recipient.x25519,
        &ss_mlkem,
        x_shared.as_bytes(),
        team_id,
        epoch,
    )?;

    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);

    let aad = pqc_wrap_aad(team_id, epoch, &Fixed(eph_pk), mlkem_ct.as_slice());
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&kek[..]));
    let ct = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: key_material,
                aad: &aad,
            },
        )
        .map_err(|_| anyhow::anyhow!("AES-256-GCM encryption failed during hybrid key wrap"))?;

    let mut envelope = Vec::with_capacity(V2_HEADER_LEN + ct.len());
    envelope.push(ENVELOPE_VERSION_V2);
    envelope.push(SUITE_MLKEM768_X25519);
    envelope.extend_from_slice(&eph_pk);
    envelope.extend_from_slice(mlkem_ct.as_slice());
    envelope.extend_from_slice(&nonce);
    envelope.extend_from_slice(&ct);
    Ok(envelope)
}

/// Unwrap a hybrid ML-KEM-768 + X25519 binary envelope (v2).
pub fn unwrap_key_v2(
    recipient: &HybridRecipientKeypair,
    team_id: Uuid,
    epoch: u64,
    envelope: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    ensure!(
        envelope.len() >= V2_HEADER_LEN + GCM_TAG_LEN,
        "hybrid key envelope v2 too short: {} bytes",
        envelope.len()
    );
    ensure!(
        envelope[0] == ENVELOPE_VERSION_V2,
        "unexpected envelope version: 0x{:02x} (expected 0x{ENVELOPE_VERSION_V2:02x})",
        envelope[0]
    );
    ensure!(
        envelope[1] == SUITE_MLKEM768_X25519,
        "unsupported hybrid suite: 0x{:02x} (expected 0x{SUITE_MLKEM768_X25519:02x})",
        envelope[1]
    );

    let eph_pk: [u8; 32] = envelope[2..34]
        .try_into()
        .context("invalid ephemeral X25519 public key slice")?;
    let mlkem_ct = &envelope[34..34 + MLKEM768_CT_LEN];
    let nonce = &envelope[34 + MLKEM768_CT_LEN..V2_HEADER_LEN];
    let ct = &envelope[V2_HEADER_LEN..];

    let x_shared = recipient
        .x25519
        .diffie_hellman(&X25519PublicKey::from(eph_pk));
    ensure!(
        x_shared.was_contributory(),
        "X25519 key agreement produced a low-order shared secret"
    );

    let mlkem_ss = recipient
        .ml_kem_dk
        .decapsulate_slice(mlkem_ct)
        .map_err(|_| anyhow::anyhow!("invalid ML-KEM-768 ciphertext length"))?;
    let mut ss_mlkem = Zeroizing::new([0u8; 32]);
    ss_mlkem.copy_from_slice(mlkem_ss.as_slice());

    let recipient_x_pk = recipient.x25519_public_bytes();
    let kek = derive_v2_kek(
        &eph_pk,
        &recipient_x_pk,
        &ss_mlkem,
        x_shared.as_bytes(),
        team_id,
        epoch,
    )?;

    let aad = pqc_wrap_aad(team_id, epoch, &Fixed(eph_pk), mlkem_ct);
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&kek[..]));
    let plaintext = cipher
        .decrypt(Nonce::from_slice(nonce), Payload { msg: ct, aad: &aad })
        .map_err(|_| {
            anyhow::anyhow!("hybrid key envelope decryption failed (tampered or wrong context)")
        })?;
    Ok(Zeroizing::new(plaintext))
}

/// Legacy classical X25519-only wrap helper (`0x01`), retained for backward-
/// compatibility testing and migration tooling. New callers must use [`wrap_key_v2`].
pub fn wrap_key_v1_classical(
    recipient_x25519_pk: &[u8; 32],
    team_id: Uuid,
    epoch: u64,
    key_material: &[u8],
) -> Result<Vec<u8>> {
    let eph = EphemeralSecret::random_from_rng(OsRng);
    let eph_pk = X25519PublicKey::from(&eph).to_bytes();
    let x_shared = eph.diffie_hellman(&X25519PublicKey::from(*recipient_x25519_pk));
    ensure!(
        x_shared.was_contributory(),
        "X25519 key agreement produced a low-order shared secret"
    );

    let kek = derive_v1_kek(
        &eph_pk,
        recipient_x25519_pk,
        x_shared.as_bytes(),
        team_id,
        epoch,
    )?;

    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);
    let aad = v1_wrap_aad(team_id, epoch, &eph_pk);
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&kek[..]));
    let ct = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: key_material,
                aad: &aad,
            },
        )
        .map_err(|_| anyhow::anyhow!("AES-256-GCM encryption failed during v1 key wrap"))?;

    let mut envelope = Vec::with_capacity(V1_HEADER_LEN + ct.len());
    envelope.push(ENVELOPE_VERSION_V1);
    envelope.extend_from_slice(&eph_pk);
    envelope.extend_from_slice(&nonce);
    envelope.extend_from_slice(&ct);
    Ok(envelope)
}

fn unwrap_key_v1_classical(
    recipient: &HybridRecipientKeypair,
    team_id: Uuid,
    epoch: u64,
    envelope: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    ensure!(
        envelope.len() >= V1_HEADER_LEN + GCM_TAG_LEN,
        "legacy key envelope v1 too short: {} bytes",
        envelope.len()
    );
    ensure!(
        envelope[0] == ENVELOPE_VERSION_V1,
        "unexpected legacy envelope version: 0x{:02x}",
        envelope[0]
    );

    let eph_pk: [u8; 32] = envelope[1..33]
        .try_into()
        .context("invalid legacy ephemeral X25519 public key slice")?;
    let nonce = &envelope[33..V1_HEADER_LEN];
    let ct = &envelope[V1_HEADER_LEN..];

    let x_shared = recipient
        .x25519
        .diffie_hellman(&X25519PublicKey::from(eph_pk));
    ensure!(
        x_shared.was_contributory(),
        "X25519 key agreement produced a low-order shared secret"
    );

    let recipient_x_pk = recipient.x25519_public_bytes();
    let kek = derive_v1_kek(
        &eph_pk,
        &recipient_x_pk,
        x_shared.as_bytes(),
        team_id,
        epoch,
    )?;

    let aad = v1_wrap_aad(team_id, epoch, &eph_pk);
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&kek[..]));
    let plaintext = cipher
        .decrypt(Nonce::from_slice(nonce), Payload { msg: ct, aad: &aad })
        .map_err(|_| anyhow::anyhow!("legacy v1 key envelope decryption failed"))?;
    Ok(Zeroizing::new(plaintext))
}

/// Unwrap either a v1 classical (`0x01`) or v2 hybrid (`0x02`) key envelope.
pub fn unwrap_key_compat(
    recipient: &HybridRecipientKeypair,
    team_id: Uuid,
    epoch: u64,
    envelope: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    match detect_envelope_version(envelope)? {
        EnvelopeVersion::V1Classical => {
            unwrap_key_v1_classical(recipient, team_id, epoch, envelope)
        }
        EnvelopeVersion::V2Hybrid => unwrap_key_v2(recipient, team_id, epoch, envelope),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn team_id(n: u8) -> Uuid {
        Uuid::from_bytes([n; 16])
    }

    #[test]
    fn v2_round_trips_and_sets_header_layout() {
        let kp = HybridRecipientKeypair::generate();
        let pk = kp.public_key();
        let tid = team_id(0x42);
        let secret = b"32-byte-team-key-material-123456";

        let env = wrap_key_v2(&pk, tid, 12, secret).unwrap();
        assert_eq!(env[0], ENVELOPE_VERSION_V2);
        assert_eq!(env[1], SUITE_MLKEM768_X25519);
        assert_eq!(env.len(), V2_HEADER_LEN + secret.len() + GCM_TAG_LEN);
        assert_eq!(
            detect_envelope_version(&env).unwrap(),
            EnvelopeVersion::V2Hybrid
        );

        let opened = unwrap_key_v2(&kp, tid, 12, &env).unwrap();
        assert_eq!(&opened[..], secret);

        // Public key serialization round-trip.
        let reloaded =
            HybridRecipientPublicKey::from_bytes(pk.x25519_bytes(), &pk.ml_kem_ek_bytes()).unwrap();
        let env2 = wrap_key_v2(&reloaded, tid, 13, secret).unwrap();
        assert_eq!(&unwrap_key_v2(&kp, tid, 13, &env2).unwrap()[..], secret);
    }

    #[test]
    fn v2_rejects_tampering_and_wrong_context() {
        let kp = HybridRecipientKeypair::generate();
        let other = HybridRecipientKeypair::generate();
        let pk = kp.public_key();
        let tid = team_id(0x10);
        let env = wrap_key_v2(&pk, tid, 3, b"secret-key").unwrap();

        // Wrong team_id / epoch / recipient.
        assert!(unwrap_key_v2(&kp, team_id(0x11), 3, &env).is_err());
        assert!(unwrap_key_v2(&kp, tid, 4, &env).is_err());
        assert!(unwrap_key_v2(&other, tid, 3, &env).is_err());

        // Flip byte in ephemeral X25519 pk, ML-KEM ciphertext, nonce, and AES ciphertext.
        for idx in [2, 34, 500, V2_HEADER_LEN - 1, env.len() - 1] {
            let mut tampered = env.clone();
            tampered[idx] ^= 0x01;
            assert!(
                unwrap_key_v2(&kp, tid, 3, &tampered).is_err(),
                "tampered byte at index {idx} must fail"
            );
        }

        // Truncated envelope.
        assert!(unwrap_key_v2(&kp, tid, 3, &env[..V2_HEADER_LEN]).is_err());
    }

    #[test]
    fn compat_unwraps_both_v1_and_v2_and_rejects_unknown() {
        let kp = HybridRecipientKeypair::generate();
        let pk = kp.public_key();
        let tid = team_id(0x77);
        let secret = b"legacy-and-hybrid-key-material!!";

        let v1 = wrap_key_v1_classical(&pk.x25519_bytes(), tid, 1, secret).unwrap();
        assert_eq!(
            detect_envelope_version(&v1).unwrap(),
            EnvelopeVersion::V1Classical
        );
        assert_eq!(&unwrap_key_compat(&kp, tid, 1, &v1).unwrap()[..], secret);

        let v2 = wrap_key_v2(&pk, tid, 2, secret).unwrap();
        assert_eq!(
            detect_envelope_version(&v2).unwrap(),
            EnvelopeVersion::V2Hybrid
        );
        assert_eq!(&unwrap_key_compat(&kp, tid, 2, &v2).unwrap()[..], secret);

        assert!(unwrap_key_compat(&kp, tid, 1, &[]).is_err());
        assert!(unwrap_key_compat(&kp, tid, 1, &[0x09, 0x01, 0x02]).is_err());
    }
}
