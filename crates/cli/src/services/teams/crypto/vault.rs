use super::{
    DeviceKeys, Result, TeamKey, TeamsCryptoError, aes_decrypt, aes_encrypt, random_nonce, verify,
    wrap_key,
};
use bssh_teams_proto::api::{AuditEvent, DeviceInfo, EncryptedEntry, VaultPayload, WrappedKey};
use bssh_teams_proto::layout;
use bssh_teams_proto::wire::{Bytes, Fixed, PublicKey32};
use rand::rngs::OsRng;
use uuid::Uuid;
use x25519_dalek::{EphemeralSecret, PublicKey as XPublic};
use zeroize::Zeroizing;

/// Wrap `key` to `recipient`, signed by the wrapping (admin) device.
pub fn wrap_team_key(
    team_id: Uuid,
    key: &TeamKey,
    recipient: &DeviceInfo,
    wrapping_device_id: Uuid,
    wrapper: &DeviceKeys,
) -> Result<WrappedKey> {
    let eph = EphemeralSecret::random_from_rng(OsRng);
    let eph_pub = XPublic::from(&eph).to_bytes();
    let recipient_pub = XPublic::from(*recipient.x25519_public.as_bytes());
    let shared = eph.diffie_hellman(&recipient_pub);
    let wk = wrap_key(&shared, &eph_pub, recipient_pub.as_bytes())?;
    drop(shared);

    let aad = layout::key_wrap_aad(
        team_id,
        key.key_version,
        recipient.device_id,
        wrapping_device_id,
    );
    let nonce = random_nonce();
    let ciphertext = aes_encrypt(&wk, &nonce, &key.bytes[..], &aad)?;

    let mut wrapped = WrappedKey {
        team_id,
        key_version: key.key_version,
        recipient_device_id: recipient.device_id,
        wrapping_device_id,
        ephemeral_public: Fixed(eph_pub),
        nonce: Fixed(nonce),
        ciphertext: Bytes(ciphertext),
        signature: Fixed::ZERO,
    };
    wrapped.signature = wrapper.sign(&layout::key_wrap_signing_bytes(&wrapped));
    Ok(wrapped)
}

/// Verify `wrapped` was signed by `trusted_admin` (a pinned Ed25519 key), then
/// unwrap it with this device's X25519 key.
pub fn unwrap_team_key(
    wrapped: &WrappedKey,
    me: &DeviceKeys,
    trusted_admin: &PublicKey32,
) -> Result<TeamKey> {
    if !verify(
        trusted_admin,
        &layout::key_wrap_signing_bytes(wrapped),
        &wrapped.signature,
    ) {
        return Err(TeamsCryptoError::UntrustedSigner);
    }
    let eph_pub = XPublic::from(*wrapped.ephemeral_public.as_bytes());
    let shared = me.x25519.diffie_hellman(&eph_pub);
    let my_pub = XPublic::from(&me.x25519).to_bytes();
    let wk = wrap_key(&shared, eph_pub.as_bytes(), &my_pub)?;
    drop(shared);

    let aad = layout::key_wrap_aad(
        wrapped.team_id,
        wrapped.key_version,
        wrapped.recipient_device_id,
        wrapped.wrapping_device_id,
    );
    let plain = aes_decrypt(&wk, wrapped.nonce.as_bytes(), &wrapped.ciphertext.0, &aad)?;
    if plain.len() != 32 {
        return Err(TeamsCryptoError::Malformed("team key (wrong length)"));
    }
    let mut bytes = Zeroizing::new([0u8; 32]);
    bytes.copy_from_slice(&plain);
    Ok(TeamKey {
        key_version: wrapped.key_version,
        bytes,
    })
}

/// Encrypt and sign a vault payload. `revision` in the result is 0.
pub fn seal_entry(
    team_id: Uuid,
    key: &TeamKey,
    entry_id: Uuid,
    base_revision: u64,
    author_device_id: Uuid,
    author: &DeviceKeys,
    payload: &VaultPayload,
) -> Result<EncryptedEntry> {
    let vk = key.vault_key(team_id);
    seal_entry_with_vault_key(
        team_id,
        key.key_version,
        &vk,
        entry_id,
        base_revision,
        author_device_id,
        author,
        payload,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "mirrors seal_entry with pre-derived vault_key to avoid repeated HKDF"
)]
pub(crate) fn seal_entry_with_vault_key(
    team_id: Uuid,
    key_version: u32,
    vk: &[u8; 32],
    entry_id: Uuid,
    base_revision: u64,
    author_device_id: Uuid,
    author: &DeviceKeys,
    payload: &VaultPayload,
) -> Result<EncryptedEntry> {
    let plain = Zeroizing::new(
        serde_json::to_vec(payload).map_err(|_| TeamsCryptoError::Malformed("vault payload"))?,
    );
    let aad = layout::entry_aad(
        team_id,
        entry_id,
        base_revision,
        key_version,
        author_device_id,
    );
    let nonce = random_nonce();
    let ciphertext = aes_encrypt(vk, &nonce, &plain, &aad)?;
    let mut entry = EncryptedEntry {
        entry_id,
        revision: 0,
        base_revision,
        key_version,
        author_device_id,
        nonce: Fixed(nonce),
        ciphertext: Bytes(ciphertext),
        signature: Fixed::ZERO,
    };
    entry.signature = author.sign(&layout::entry_signing_bytes(team_id, &entry));
    Ok(entry)
}

/// Verify the author's Ed25519 signature over `entry` without decrypting it.
pub fn verify_entry_signature(
    team_id: Uuid,
    entry: &EncryptedEntry,
    author_ed25519: &PublicKey32,
) -> Result<()> {
    if !verify(
        author_ed25519,
        &layout::entry_signing_bytes(team_id, entry),
        &entry.signature,
    ) {
        return Err(TeamsCryptoError::BadSignature);
    }
    Ok(())
}

/// Verify the author's signature, then decrypt. `key` must match
/// `entry.key_version`.
pub fn open_entry(
    team_id: Uuid,
    key: &TeamKey,
    entry: &EncryptedEntry,
    author_ed25519: &PublicKey32,
) -> Result<VaultPayload> {
    let vk = key.vault_key(team_id);
    open_entry_with_vault_key(team_id, key.key_version, &vk, entry, author_ed25519)
}

pub(crate) fn open_entry_with_vault_key(
    team_id: Uuid,
    key_version: u32,
    vk: &[u8; 32],
    entry: &EncryptedEntry,
    author_ed25519: &PublicKey32,
) -> Result<VaultPayload> {
    verify_entry_signature(team_id, entry, author_ed25519)?;
    if key_version != entry.key_version {
        return Err(TeamsCryptoError::Malformed("entry (key version mismatch)"));
    }
    let aad = layout::entry_aad(
        team_id,
        entry.entry_id,
        entry.base_revision,
        entry.key_version,
        entry.author_device_id,
    );
    let plain = aes_decrypt(vk, entry.nonce.as_bytes(), &entry.ciphertext.0, &aad)?;
    serde_json::from_slice(&plain).map_err(|_| TeamsCryptoError::Malformed("vault payload"))
}

/// Fill in `event.signature` over `layout::audit_signing_bytes`.
pub fn sign_audit_event(event: &mut AuditEvent, keys: &DeviceKeys) {
    event.signature = keys.sign(&layout::audit_signing_bytes(event));
}

pub fn verify_audit_event(event: &AuditEvent, device_ed25519: &PublicKey32) -> Result<()> {
    if verify(
        device_ed25519,
        &layout::audit_signing_bytes(event),
        &event.signature,
    ) {
        Ok(())
    } else {
        Err(TeamsCryptoError::BadSignature)
    }
}
