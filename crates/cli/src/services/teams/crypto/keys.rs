use super::{Result, TeamsCryptoError, random_bytes, verify};
use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use bssh_teams_proto::api::NewDevice;
use bssh_teams_proto::layout;
use bssh_teams_proto::wire::{Fixed, PublicKey32, Signature64};
use ed25519_dalek::{Signer, SigningKey};
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use uuid::Uuid;
use x25519_dalek::{PublicKey as XPublic, StaticSecret};
use zeroize::Zeroizing;

/// Version byte of the serialized (pre-encryption) device secrets.
const DEVICE_SECRETS_V1: u8 = 1;

/// A device's two private keys (X25519 for receiving team keys, Ed25519 for
/// signing). Zeroized on drop; never serialized except via [`DeviceKeys::seal`].
/// Deliberately not `Clone` and its `Debug` is redacted.
pub struct DeviceKeys {
    pub(super) x25519: StaticSecret,
    ed25519: SigningKey,
}

impl std::fmt::Debug for DeviceKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DeviceKeys(<redacted>)")
    }
}

impl DeviceKeys {
    /// Fresh keys from the OS RNG.
    pub fn generate() -> Self {
        let x = random_bytes::<32>();
        let e = random_bytes::<32>();
        Self::from_secrets(&x, &e)
    }

    pub(super) fn from_secrets(x25519: &[u8; 32], ed25519_seed: &[u8; 32]) -> Self {
        Self {
            x25519: StaticSecret::from(*x25519),
            ed25519: SigningKey::from_bytes(ed25519_seed),
        }
    }

    /// Public half, as registered with the server.
    pub fn to_new_device(&self, name: &str) -> NewDevice {
        NewDevice {
            name: name.to_string(),
            x25519_public: self.x25519_public(),
            ed25519_public: self.ed25519_public(),
        }
    }

    pub fn ed25519_public(&self) -> PublicKey32 {
        Fixed(self.ed25519.verifying_key().to_bytes())
    }

    pub fn x25519_public(&self) -> PublicKey32 {
        Fixed(XPublic::from(&self.x25519).to_bytes())
    }

    /// Encrypt both private keys with `passphrase` using `services::crypto`
    /// (Argon2id + AES-256-GCM, v2 format). Plaintext layout:
    /// `0x01 ‖ x25519_secret (32) ‖ ed25519_seed (32)`.
    pub fn seal(&self, passphrase: &str) -> Result<Vec<u8>> {
        let mut plain = Zeroizing::new(Vec::with_capacity(65));
        plain.push(DEVICE_SECRETS_V1);
        plain.extend_from_slice(&self.x25519.to_bytes());
        plain.extend_from_slice(&self.ed25519.to_bytes());
        crate::services::crypto::encrypt_data(&plain, passphrase)
            .map_err(|e| TeamsCryptoError::Sealed(e.to_string()))
    }

    pub fn unseal(sealed: &[u8], passphrase: &str) -> Result<Self> {
        let plain = Zeroizing::new(
            crate::services::crypto::decrypt_data(sealed, passphrase)
                .map_err(|e| TeamsCryptoError::Sealed(e.to_string()))?,
        );
        if plain.len() != 65 || plain[0] != DEVICE_SECRETS_V1 {
            return Err(TeamsCryptoError::Sealed(
                "unrecognised device key format".into(),
            ));
        }
        let mut x = Zeroizing::new([0u8; 32]);
        let mut e = Zeroizing::new([0u8; 32]);
        x.copy_from_slice(&plain[1..33]);
        e.copy_from_slice(&plain[33..65]);
        Ok(Self::from_secrets(&x, &e))
    }

    /// Both private keys as `x25519_secret (32) ‖ ed25519_seed (32)`, for the
    /// 0600 credential file of an agent (which has no passphrase to type).
    pub fn to_secret_bytes(&self) -> Zeroizing<[u8; 64]> {
        let mut out = Zeroizing::new([0u8; 64]);
        out[..32].copy_from_slice(&self.x25519.to_bytes());
        out[32..].copy_from_slice(&self.ed25519.to_bytes());
        out
    }

    pub fn from_secret_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != 64 {
            return Err(TeamsCryptoError::Malformed("device secrets (wrong length)"));
        }
        let mut x = Zeroizing::new([0u8; 32]);
        let mut e = Zeroizing::new([0u8; 32]);
        x.copy_from_slice(&bytes[..32]);
        e.copy_from_slice(&bytes[32..]);
        Ok(Self::from_secrets(&x, &e))
    }

    pub(super) fn sign(&self, msg: &[u8]) -> Signature64 {
        Fixed(self.ed25519.sign(msg).to_bytes())
    }

    /// Signature over `layout::auth_signing_bytes`.
    pub fn sign_auth_challenge(
        &self,
        challenge_id: Uuid,
        device_id: Uuid,
        nonce: &PublicKey32,
    ) -> Signature64 {
        self.sign(&layout::auth_signing_bytes(challenge_id, device_id, nonce))
    }
}

/// A team key `TK_v`. Zeroized on drop; `Debug` is redacted.
pub struct TeamKey {
    pub(super) key_version: u32,
    pub(super) bytes: Zeroizing<[u8; 32]>,
}

impl std::fmt::Debug for TeamKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TeamKey(v{}, <redacted>)", self.key_version)
    }
}

impl TeamKey {
    pub fn generate(key_version: u32) -> Self {
        Self {
            key_version,
            bytes: random_bytes::<32>(),
        }
    }

    pub fn key_version(&self) -> u32 {
        self.key_version
    }

    /// `VK_v = HKDF-SHA256(salt = team_id, ikm = TK_v, info = VAULT_KEY ‖ key_version)`.
    pub(crate) fn vault_key(&self, team_id: Uuid) -> Zeroizing<[u8; 32]> {
        const INFO_LEN: usize = layout::kdf::VAULT_KEY.len() + 4;
        let mut info = [0u8; INFO_LEN];
        info[..layout::kdf::VAULT_KEY.len()].copy_from_slice(layout::kdf::VAULT_KEY);
        info[layout::kdf::VAULT_KEY.len()..].copy_from_slice(&self.key_version.to_be_bytes());
        let hk = Hkdf::<Sha256>::new(Some(team_id.as_bytes()), &self.bytes[..]);
        let mut out = Zeroizing::new([0u8; 32]);
        // 32 bytes is far below the HKDF-SHA256 limit; this cannot fail.
        let _ = hk.expand(&info, &mut out[..]);
        out
    }

    /// `AK_v = HKDF-SHA256(salt = team_id, ikm = TK_v, info = AUDIT_KEY ‖ key_version)`.
    pub(crate) fn audit_key(&self, team_id: Uuid) -> Zeroizing<[u8; 32]> {
        const INFO_LEN: usize = layout::kdf::AUDIT_KEY.len() + 4;
        let mut info = [0u8; INFO_LEN];
        info[..layout::kdf::AUDIT_KEY.len()].copy_from_slice(layout::kdf::AUDIT_KEY);
        info[layout::kdf::AUDIT_KEY.len()..].copy_from_slice(&self.key_version.to_be_bytes());
        let hk = Hkdf::<Sha256>::new(Some(team_id.as_bytes()), &self.bytes[..]);
        let mut out = Zeroizing::new([0u8; 32]);
        let _ = hk.expand(&info, &mut out[..]);
        out
    }
}

/// Sign an arbitrary byte string with a device key (credential tests, tokens).
pub fn sign_with(keys: &DeviceKeys, msg: &[u8]) -> Signature64 {
    keys.sign(msg)
}

/// Verify a signature made by [`sign_with`].
pub fn verify_with(pk: &PublicKey32, msg: &[u8], sig: &Signature64) -> bool {
    verify(pk, msg, sig)
}

/// OpenSSH-style fingerprint of an Ed25519 key, `SHA256:<base64 no padding>`,
/// shown to admins and pinned by invitees.
pub fn fingerprint(ed25519: &PublicKey32) -> String {
    let algo = b"ssh-ed25519";
    let mut blob = Vec::with_capacity(4 + algo.len() + 4 + 32);
    blob.extend_from_slice(&(algo.len() as u32).to_be_bytes());
    blob.extend_from_slice(algo);
    blob.extend_from_slice(&32u32.to_be_bytes());
    blob.extend_from_slice(ed25519.as_bytes());
    format!("SHA256:{}", STANDARD_NO_PAD.encode(Sha256::digest(&blob)))
}
