//! bssh AI cryptography: audit detail sealing, agent policies, and approval relay.

use super::{
    DeviceKeys, Result, TeamKey, TeamsCryptoError, aes_decrypt, aes_encrypt, random_bytes,
    random_nonce, verify, wrap_key_with,
};
use bssh_teams_proto::api::{
    AuditDetail, AuditEvent, RelayKind, RelayMessage, RelayRecipient, SignedAgentPolicy,
};
use bssh_teams_proto::layout;
use bssh_teams_proto::wire::{Bytes, Fixed, PublicKey32};
use rand::rngs::OsRng;
use uuid::Uuid;
use x25519_dalek::{EphemeralSecret, PublicKey as XPublic};
use zeroize::Zeroizing;

/// Encrypt `plaintext` as the detail of `event` (which must not have one yet).
/// Call before [`super::sign_audit_event`]: the signature covers the ciphertext.
pub fn seal_audit_detail(
    team_id: Uuid,
    key: &TeamKey,
    event: &AuditEvent,
    plaintext: &[u8],
) -> Result<AuditDetail> {
    let ak = key.audit_key(team_id);
    seal_audit_detail_with_key(key.key_version, &ak, event, plaintext)
}

pub(crate) fn seal_audit_detail_with_key(
    key_version: u32,
    ak: &[u8; 32],
    event: &AuditEvent,
    plaintext: &[u8],
) -> Result<AuditDetail> {
    let aad = layout::audit_detail_aad(event, key_version);
    let nonce = random_nonce();
    let ciphertext = aes_encrypt(ak, &nonce, plaintext, &aad)?;
    Ok(AuditDetail {
        key_version,
        nonce: Fixed(nonce),
        ciphertext: Bytes(ciphertext),
    })
}

/// Decrypt an event's detail. The caller verifies the event signature first.
pub fn open_audit_detail(
    team_id: Uuid,
    key: &TeamKey,
    event: &AuditEvent,
) -> Result<Zeroizing<Vec<u8>>> {
    let ak = key.audit_key(team_id);
    open_audit_detail_with_key(key.key_version, &ak, event)
}

pub(crate) fn open_audit_detail_with_key(
    key_version: u32,
    ak: &[u8; 32],
    event: &AuditEvent,
) -> Result<Zeroizing<Vec<u8>>> {
    let detail = event
        .detail
        .as_ref()
        .ok_or(TeamsCryptoError::Malformed("audit event (no detail)"))?;
    if detail.key_version != key_version {
        return Err(TeamsCryptoError::Malformed(
            "audit detail (key version mismatch)",
        ));
    }
    let aad = layout::audit_detail_aad(event, detail.key_version);
    aes_decrypt(ak, detail.nonce.as_bytes(), &detail.ciphertext.0, &aad)
}

/// Sign an agent policy as an admin device.
pub fn sign_policy(team_id: Uuid, policy: &mut SignedAgentPolicy, signer: &DeviceKeys) {
    policy.signature = signer.sign(&layout::policy_signing_bytes(team_id, policy));
}

/// Check an agent policy against the pinned admin key.
pub fn verify_policy(
    team_id: Uuid,
    policy: &SignedAgentPolicy,
    admin_ed25519: &PublicKey32,
) -> Result<()> {
    if verify(
        admin_ed25519,
        &layout::policy_signing_bytes(team_id, policy),
        &policy.signature,
    ) {
        Ok(())
    } else {
        Err(TeamsCryptoError::UntrustedSigner)
    }
}

/// A device a relay message is encrypted to.
#[derive(Debug, Clone)]
pub struct RelayTarget {
    pub device_id: Uuid,
    pub x25519_public: PublicKey32,
}

/// Fields of a relay message chosen by the sender.
#[derive(Debug, Clone)]
pub struct RelayDraft {
    pub team_id: Uuid,
    pub request_id: Uuid,
    pub kind: RelayKind,
    pub sender_device_id: Uuid,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub expires_at: chrono::DateTime<chrono::Utc>,
}

/// Encrypt `payload` to every target and sign the result as the sender.
pub fn seal_relay(
    draft: &RelayDraft,
    payload: &[u8],
    targets: &[RelayTarget],
    sender: &DeviceKeys,
) -> Result<RelayMessage> {
    use chrono::SubsecRound;
    if targets.is_empty() {
        return Err(TeamsCryptoError::Malformed("relay message (no recipients)"));
    }
    let mut m = RelayMessage {
        message_id: Uuid::new_v4(),
        team_id: draft.team_id,
        request_id: draft.request_id,
        kind: draft.kind,
        sender_device_id: draft.sender_device_id,
        // Only millisecond precision is signed.
        created_at: draft.created_at.trunc_subsecs(3),
        expires_at: draft.expires_at.trunc_subsecs(3),
        nonce: Fixed::ZERO,
        ciphertext: Bytes(Vec::new()),
        recipients: Vec::new(),
        signature: Fixed::ZERO,
    };
    let ck = random_bytes::<32>();
    let nonce = random_nonce();
    m.ciphertext = Bytes(aes_encrypt(&ck, &nonce, payload, &layout::relay_aad(&m))?);
    m.nonce = Fixed(nonce);
    for t in targets {
        let eph = EphemeralSecret::random_from_rng(OsRng);
        let eph_pub = XPublic::from(&eph).to_bytes();
        let their = XPublic::from(*t.x25519_public.as_bytes());
        let shared = eph.diffie_hellman(&their);
        let wk = wrap_key_with(&shared, &eph_pub, their.as_bytes(), layout::kdf::RELAY_WRAP)?;
        drop(shared);
        let rn = random_nonce();
        let wrapped = aes_encrypt(
            &wk,
            &rn,
            &ck[..],
            &layout::relay_wrap_aad(m.message_id, t.device_id),
        )?;
        m.recipients.push(RelayRecipient {
            device_id: t.device_id,
            ephemeral_public: Fixed(eph_pub),
            nonce: Fixed(rn),
            wrapped_key: Bytes(wrapped),
        });
    }
    m.signature = sender.sign(&layout::relay_signing_bytes(&m));
    Ok(m)
}

/// Verify a relay message against `sender_ed25519` (a key the receiver
/// trusts for `m.sender_device_id`), then decrypt it as `my_device_id`.
pub fn open_relay(
    m: &RelayMessage,
    my_device_id: Uuid,
    me: &DeviceKeys,
    sender_ed25519: &PublicKey32,
) -> Result<Zeroizing<Vec<u8>>> {
    if !verify(
        sender_ed25519,
        &layout::relay_signing_bytes(m),
        &m.signature,
    ) {
        return Err(TeamsCryptoError::BadSignature);
    }
    let rec = m
        .recipients
        .iter()
        .find(|r| r.device_id == my_device_id)
        .ok_or(TeamsCryptoError::Malformed(
            "relay message (not addressed to this device)",
        ))?;
    let eph_pub = XPublic::from(*rec.ephemeral_public.as_bytes());
    let shared = me.x25519.diffie_hellman(&eph_pub);
    let my_pub = XPublic::from(&me.x25519).to_bytes();
    let wk = wrap_key_with(
        &shared,
        eph_pub.as_bytes(),
        &my_pub,
        layout::kdf::RELAY_WRAP,
    )?;
    drop(shared);
    let ck = aes_decrypt(
        &wk,
        rec.nonce.as_bytes(),
        &rec.wrapped_key.0,
        &layout::relay_wrap_aad(m.message_id, my_device_id),
    )?;
    if ck.len() != 32 {
        return Err(TeamsCryptoError::Malformed(
            "relay content key (wrong length)",
        ));
    }
    let mut key = Zeroizing::new([0u8; 32]);
    key.copy_from_slice(&ck);
    aes_decrypt(
        &key,
        m.nonce.as_bytes(),
        &m.ciphertext.0,
        &layout::relay_aad(m),
    )
}
