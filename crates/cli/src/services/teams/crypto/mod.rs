//! Client-side cryptography for bssh Teams.
//!
//! Implements the recipes in `crates/teams-proto/PROTOCOL.md` exactly. Every
//! authenticated or signed byte string comes from `bssh_teams_proto::layout`;
//! never build one by hand here.

mod ai;
mod keys;
mod vault;

#[cfg(test)]
mod tests;

pub use ai::{
    RelayDraft, RelayTarget, open_audit_detail, open_relay, seal_audit_detail, seal_relay,
    sign_policy, verify_policy,
};
pub(crate) use ai::{open_audit_detail_with_key, seal_audit_detail_with_key};
pub use keys::{DeviceKeys, TeamKey, fingerprint, sign_with, verify_with};
pub use vault::{
    open_entry, seal_entry, sign_audit_event, unwrap_team_key, verify_audit_event,
    verify_entry_signature, wrap_team_key,
};
pub(crate) use vault::{open_entry_with_vault_key, seal_entry_with_vault_key};

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, Key, KeyInit, Nonce};
use bssh_teams_proto::layout;
use bssh_teams_proto::wire::{PublicKey32, Signature64};
use ed25519_dalek::VerifyingKey;
use hkdf::Hkdf;
use rand::RngCore;
use rand::rngs::OsRng;
use sha2::Sha256;
use thiserror::Error;
use zeroize::Zeroizing;

#[derive(Debug, Error)]
pub enum TeamsCryptoError {
    #[error("signature verification failed")]
    BadSignature,
    #[error("decryption failed (wrong key or tampered data)")]
    Decrypt,
    #[error("wrapped key was not signed by a trusted admin device")]
    UntrustedSigner,
    #[error("key agreement produced a weak shared secret")]
    WeakKey,
    #[error("malformed {0}")]
    Malformed(&'static str),
    #[error("sealed device keys: {0}")]
    Sealed(String),
}

pub type Result<T> = std::result::Result<T, TeamsCryptoError>;

fn random_bytes<const N: usize>() -> Zeroizing<[u8; N]> {
    let mut b = Zeroizing::new([0u8; N]);
    OsRng.fill_bytes(&mut b[..]);
    b
}

fn random_nonce() -> [u8; 12] {
    let mut n = [0u8; 12];
    OsRng.fill_bytes(&mut n);
    n
}

fn aes_encrypt(key: &[u8; 32], nonce: &[u8; 12], msg: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key))
        .encrypt(Nonce::from_slice(nonce), Payload { msg, aad })
        .map_err(|_| TeamsCryptoError::Malformed("plaintext (encryption failed)"))
}

fn aes_decrypt(
    key: &[u8; 32],
    nonce: &[u8; 12],
    ct: &[u8],
    aad: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key))
        .decrypt(Nonce::from_slice(nonce), Payload { msg: ct, aad })
        .map(Zeroizing::new)
        .map_err(|_| TeamsCryptoError::Decrypt)
}

fn verify(pk: &PublicKey32, msg: &[u8], sig: &Signature64) -> bool {
    let Ok(vk) = VerifyingKey::from_bytes(pk.as_bytes()) else {
        return false;
    };
    let sig = ed25519_dalek::Signature::from_bytes(sig.as_bytes());
    vk.verify_strict(msg, &sig).is_ok()
}

/// `wrap_key = HKDF(salt = eph_pub ‖ recipient_pub, ikm = shared, info = KDF_KEY_WRAP)`.
fn wrap_key(
    shared: &x25519_dalek::SharedSecret,
    eph_pub: &[u8; 32],
    recipient_pub: &[u8; 32],
) -> Result<Zeroizing<[u8; 32]>> {
    wrap_key_with(shared, eph_pub, recipient_pub, layout::kdf::KEY_WRAP)
}

fn wrap_key_with(
    shared: &x25519_dalek::SharedSecret,
    eph_pub: &[u8; 32],
    recipient_pub: &[u8; 32],
    info: &[u8],
) -> Result<Zeroizing<[u8; 32]>> {
    if !shared.was_contributory() {
        return Err(TeamsCryptoError::WeakKey);
    }
    let mut salt = [0u8; 64];
    salt[..32].copy_from_slice(eph_pub);
    salt[32..].copy_from_slice(recipient_pub);
    let hk = Hkdf::<Sha256>::new(Some(&salt), shared.as_bytes());
    let mut out = Zeroizing::new([0u8; 32]);
    hk.expand(info, &mut out[..])
        .map_err(|_| TeamsCryptoError::Malformed("key derivation"))?;
    Ok(out)
}
