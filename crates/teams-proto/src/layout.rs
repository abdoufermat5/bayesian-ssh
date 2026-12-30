//! The exact bytes that are authenticated (AEAD associated data), signed
//! (Ed25519) or hashed. Client and server must both build them with these
//! functions; never re-derive a layout by hand.
//!
//! Conventions: every layout starts with a NUL-terminated domain tag, so a
//! signature for one purpose can never verify as another. UUIDs are their 16
//! raw bytes, integers are big-endian, timestamps are Unix milliseconds (i64).

use crate::api::{AuditEvent, EncryptedEntry, RelayMessage, SignedAgentPolicy, WrappedKey};
use crate::wire::{Hash32, Nonce12, PublicKey32};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Domain separation tags.
pub mod domain {
    pub const ENTRY: &[u8] = b"bssh-teams/v1/entry\0";
    pub const KEY_WRAP: &[u8] = b"bssh-teams/v1/key-wrap\0";
    pub const AUDIT: &[u8] = b"bssh-teams/v1/audit\0";
    pub const AUTH: &[u8] = b"bssh-teams/v1/auth\0";
    /// Audit events with an actor or detail, or of an AI kind (tags 5+).
    /// Events of kinds 1 to 4 without either keep the [`AUDIT`] layout.
    pub const AUDIT_V2: &[u8] = b"bssh-teams/v2/audit\0";
    /// Detail of an AI audit event (AEAD associated data).
    pub const AUDIT_DETAIL: &[u8] = b"bssh-teams/v2/audit-detail\0";
    /// Admin-signed agent policy.
    pub const POLICY: &[u8] = b"bssh-teams/v2/agent-policy\0";
    /// Approval relay messages (AEAD associated data and signature).
    pub const RELAY: &[u8] = b"bssh-teams/v2/relay\0";
    /// Content-key wrap inside a relay message (AEAD associated data).
    pub const RELAY_WRAP: &[u8] = b"bssh-teams/v2/relay-wrap\0";
}

/// HKDF-SHA256 `info` strings. See `PROTOCOL.md` for salts and inputs.
pub mod kdf {
    /// Vault key: `HKDF(salt = team_id, ikm = team_key, info = VAULT_KEY ‖ key_version)`.
    pub const VAULT_KEY: &[u8] = b"bssh-teams/v1/vault-key";
    /// Key wrap: `HKDF(salt = ephemeral_pub ‖ recipient_pub, ikm = X25519(eph, recipient), info = KEY_WRAP)`.
    pub const KEY_WRAP: &[u8] = b"bssh-teams/v1/key-wrap";
    /// Audit key: `HKDF(salt = team_id, ikm = team_key, info = AUDIT_KEY ‖ key_version)`.
    pub const AUDIT_KEY: &[u8] = b"bssh-teams/v2/audit-key";
    /// Relay content-key wrap: like [`KEY_WRAP`], with this `info`.
    pub const RELAY_WRAP: &[u8] = b"bssh-teams/v2/relay-wrap";
}

fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

/// Fixed-size stack byte writer for canonical AAD and signing layouts.
struct ArrayWriter<const N: usize> {
    buf: [u8; N],
    pos: usize,
}

impl<const N: usize> ArrayWriter<N> {
    fn new() -> Self {
        Self {
            buf: [0u8; N],
            pos: 0,
        }
    }

    fn push_bytes(&mut self, bytes: &[u8]) {
        let end = self.pos + bytes.len();
        self.buf[self.pos..end].copy_from_slice(bytes);
        self.pos = end;
    }

    fn push_byte(&mut self, byte: u8) {
        self.buf[self.pos] = byte;
        self.pos += 1;
    }

    fn finish(self) -> [u8; N] {
        debug_assert_eq!(self.pos, N);
        self.buf
    }
}

/// Internal sink implemented for [`Vec<u8>`] and [`Sha256`] so canonical layouts
/// can be either materialized into a buffer or streamed directly into a hash
/// without heap allocation.
trait ByteSink {
    fn push_bytes(&mut self, bytes: &[u8]);

    fn push_byte(&mut self, byte: u8) {
        self.push_bytes(&[byte]);
    }
}

impl ByteSink for Vec<u8> {
    fn push_bytes(&mut self, bytes: &[u8]) {
        self.extend_from_slice(bytes);
    }

    fn push_byte(&mut self, byte: u8) {
        self.push(byte);
    }
}

impl ByteSink for Sha256 {
    fn push_bytes(&mut self, bytes: &[u8]) {
        self.update(bytes);
    }
}

/// Byte length of [`entry_aad_bytes`].
pub const ENTRY_AAD_LEN: usize = domain::ENTRY.len() + 16 * 3 + 8 + 4;

/// Stack-allocated AEAD associated data for a vault entry.
///
/// `ENTRY ‖ team_id ‖ entry_id ‖ base_revision ‖ key_version ‖ author_device_id`
pub fn entry_aad_bytes(
    team_id: Uuid,
    entry_id: Uuid,
    base_revision: u64,
    key_version: u32,
    author_device_id: Uuid,
) -> [u8; ENTRY_AAD_LEN] {
    let mut w = ArrayWriter::<ENTRY_AAD_LEN>::new();
    w.push_bytes(domain::ENTRY);
    w.push_bytes(team_id.as_bytes());
    w.push_bytes(entry_id.as_bytes());
    w.push_bytes(&base_revision.to_be_bytes());
    w.push_bytes(&key_version.to_be_bytes());
    w.push_bytes(author_device_id.as_bytes());
    w.finish()
}

/// AEAD associated data for a vault entry.
///
/// `ENTRY ‖ team_id ‖ entry_id ‖ base_revision ‖ key_version ‖ author_device_id`
pub fn entry_aad(
    team_id: Uuid,
    entry_id: Uuid,
    base_revision: u64,
    key_version: u32,
    author_device_id: Uuid,
) -> Vec<u8> {
    entry_aad_bytes(
        team_id,
        entry_id,
        base_revision,
        key_version,
        author_device_id,
    )
    .to_vec()
}

/// Bytes the author device signs for a vault entry:
/// `entry_aad ‖ nonce ‖ SHA-256(ciphertext)`.
///
/// The server verifies this signature before accepting a push, which stops a
/// removed member's device from writing even though it can't read new entries.
pub fn entry_signing_bytes(team_id: Uuid, entry: &EncryptedEntry) -> Vec<u8> {
    let aad = entry_aad_bytes(
        team_id,
        entry.entry_id,
        entry.base_revision,
        entry.key_version,
        entry.author_device_id,
    );
    let mut b = Vec::with_capacity(ENTRY_AAD_LEN + NONCE_LEN + 32);
    b.extend_from_slice(&aad);
    b.extend_from_slice(entry.nonce.as_bytes());
    b.extend_from_slice(&sha256(&entry.ciphertext.0));
    b
}

/// Byte length of [`key_wrap_aad_bytes`].
pub const KEY_WRAP_AAD_LEN: usize = domain::KEY_WRAP.len() + 16 * 3 + 4;

/// Stack-allocated AEAD associated data for a wrapped team key.
///
/// `KEY_WRAP ‖ team_id ‖ key_version ‖ recipient_device_id ‖ wrapping_device_id`
pub fn key_wrap_aad_bytes(
    team_id: Uuid,
    key_version: u32,
    recipient_device_id: Uuid,
    wrapping_device_id: Uuid,
) -> [u8; KEY_WRAP_AAD_LEN] {
    let mut w = ArrayWriter::<KEY_WRAP_AAD_LEN>::new();
    w.push_bytes(domain::KEY_WRAP);
    w.push_bytes(team_id.as_bytes());
    w.push_bytes(&key_version.to_be_bytes());
    w.push_bytes(recipient_device_id.as_bytes());
    w.push_bytes(wrapping_device_id.as_bytes());
    w.finish()
}

/// AEAD associated data for a wrapped team key.
///
/// `KEY_WRAP ‖ team_id ‖ key_version ‖ recipient_device_id ‖ wrapping_device_id`
pub fn key_wrap_aad(
    team_id: Uuid,
    key_version: u32,
    recipient_device_id: Uuid,
    wrapping_device_id: Uuid,
) -> Vec<u8> {
    key_wrap_aad_bytes(
        team_id,
        key_version,
        recipient_device_id,
        wrapping_device_id,
    )
    .to_vec()
}

/// Bytes the wrapping (admin) device signs:
/// `key_wrap_aad ‖ ephemeral_public ‖ nonce ‖ SHA-256(ciphertext)`.
///
/// Recipients only accept a wrapped key whose signer is a pinned admin device,
/// so the server can't hand them a team key of its own choosing.
pub fn key_wrap_signing_bytes(key: &WrappedKey) -> Vec<u8> {
    let aad = key_wrap_aad_bytes(
        key.team_id,
        key.key_version,
        key.recipient_device_id,
        key.wrapping_device_id,
    );
    let mut b = Vec::with_capacity(KEY_WRAP_AAD_LEN + 32 + NONCE_LEN + 32);
    b.extend_from_slice(&aad);
    b.extend_from_slice(key.ephemeral_public.as_bytes());
    b.extend_from_slice(key.nonce.as_bytes());
    b.extend_from_slice(&sha256(&key.ciphertext.0));
    b
}

/// Byte length of [`auth_signing_bytes_array`].
pub const AUTH_SIGNING_BYTES_LEN: usize = domain::AUTH.len() + 16 * 2 + 32;

/// Stack-allocated bytes a device signs to answer an auth challenge:
/// `AUTH ‖ challenge_id ‖ device_id ‖ challenge_nonce`.
pub fn auth_signing_bytes_array(
    challenge_id: Uuid,
    device_id: Uuid,
    nonce: &PublicKey32,
) -> [u8; AUTH_SIGNING_BYTES_LEN] {
    let mut w = ArrayWriter::<AUTH_SIGNING_BYTES_LEN>::new();
    w.push_bytes(domain::AUTH);
    w.push_bytes(challenge_id.as_bytes());
    w.push_bytes(device_id.as_bytes());
    w.push_bytes(nonce.as_bytes());
    w.finish()
}

/// Bytes a device signs to answer an auth challenge:
/// `AUTH ‖ challenge_id ‖ device_id ‖ challenge_nonce`.
///
/// Security note: this v1 layout does not include the server origin/URL.
/// Clients rely on per-server device keypairs (and per-server `device_id`s)
/// to prevent cross-server replay; any future protocol v2 that shares device
/// keypairs across origins should bind the server origin in the signed bytes.
pub fn auth_signing_bytes(challenge_id: Uuid, device_id: Uuid, nonce: &PublicKey32) -> Vec<u8> {
    auth_signing_bytes_array(challenge_id, device_id, nonce).to_vec()
}

/// Does this event use the original (v1) signing layout? Kinds 1 to 4 with
/// neither actor nor detail do, so every event signed before bssh AI still
/// verifies byte for byte.
pub fn audit_is_v1(event: &AuditEvent) -> bool {
    !event.kind.is_ai() && event.actor.is_none() && event.detail.is_none()
}

fn audit_fixed_fields<S: ByteSink>(sink: &mut S, event: &AuditEvent) {
    sink.push_bytes(event.team_id.as_bytes());
    sink.push_bytes(event.event_id.as_bytes());
    sink.push_bytes(event.device_id.as_bytes());
    sink.push_bytes(&event.seq.to_be_bytes());
    sink.push_byte(event.kind.tag());
    sink.push_bytes(event.entry_id.unwrap_or(Uuid::nil()).as_bytes());
    sink.push_bytes(&event.occurred_at.timestamp_millis().to_be_bytes());
    sink.push_bytes(event.prev_hash.as_bytes());
}

fn push_str<S: ByteSink>(sink: &mut S, s: &str) {
    let len = u32::try_from(s.len()).expect("string length exceeds u32::MAX");
    sink.push_bytes(&len.to_be_bytes());
    sink.push_bytes(s.as_bytes());
}

const AUDIT_FIXED_LEN: usize = 16 * 4 + 8 + 1 + 8 + 32;

fn audit_signing_bytes_len(event: &AuditEvent) -> usize {
    if audit_is_v1(event) {
        return domain::AUDIT.len() + AUDIT_FIXED_LEN;
    }
    let actor_len = match &event.actor {
        None => 1,
        Some(a) => {
            let obo_len = match &a.on_behalf_of {
                None => 1,
                Some(o) => 1 + 4 + o.len(),
            };
            1 + 1 + 4 + a.name.len() + obo_len
        }
    };
    let detail_len = match &event.detail {
        None => 1,
        Some(_) => 1 + 4 + NONCE_LEN + 32,
    };
    domain::AUDIT_V2.len() + AUDIT_FIXED_LEN + actor_len + detail_len
}

fn write_audit_signing_bytes<S: ByteSink>(sink: &mut S, event: &AuditEvent) {
    if audit_is_v1(event) {
        sink.push_bytes(domain::AUDIT);
        audit_fixed_fields(sink, event);
        return;
    }
    sink.push_bytes(domain::AUDIT_V2);
    audit_fixed_fields(sink, event);
    match &event.actor {
        None => sink.push_byte(0),
        Some(a) => {
            sink.push_byte(1);
            sink.push_byte(match a.kind {
                crate::api::MemberKind::Human => 1,
                crate::api::MemberKind::Agent => 2,
            });
            push_str(sink, &a.name);
            match &a.on_behalf_of {
                None => sink.push_byte(0),
                Some(o) => {
                    sink.push_byte(1);
                    push_str(sink, o);
                }
            }
        }
    }
    match &event.detail {
        None => sink.push_byte(0),
        Some(d) => {
            sink.push_byte(1);
            sink.push_bytes(&d.key_version.to_be_bytes());
            sink.push_bytes(d.nonce.as_bytes());
            sink.push_bytes(&sha256(&d.ciphertext.0));
        }
    }
}

/// Bytes a device signs for an audit event.
///
/// v1 (kinds 1 to 4, no actor, no detail):
/// `AUDIT ‖ team_id ‖ event_id ‖ device_id ‖ seq ‖ kind ‖ entry_id|zeros ‖ occurred_at_ms ‖ prev_hash`.
///
/// v2 (everything else): `AUDIT_V2 ‖` the same fixed fields `‖ actor ‖ detail`, where
/// `actor` is `0x00`, or `0x01 ‖ kind (1 human, 2 agent) ‖ len32 ‖ name ‖ flag ‖ [len32 ‖ on_behalf_of]`,
/// and `detail` is `0x00`, or `0x01 ‖ key_version ‖ nonce ‖ SHA-256(ciphertext)`.
///
/// # Panics
///
/// Panics if `actor.name` or `actor.on_behalf_of` exceeds `u32::MAX` bytes.
pub fn audit_signing_bytes(event: &AuditEvent) -> Vec<u8> {
    let mut b = Vec::with_capacity(audit_signing_bytes_len(event));
    write_audit_signing_bytes(&mut b, event);
    b
}

/// Byte length of [`audit_detail_aad_bytes`].
pub const AUDIT_DETAIL_AAD_LEN: usize = domain::AUDIT_DETAIL.len() + 16 * 3 + 1 + 4;

/// Stack-allocated AEAD associated data of an audit event's encrypted detail:
/// `AUDIT_DETAIL ‖ team_id ‖ event_id ‖ device_id ‖ kind ‖ key_version`.
pub fn audit_detail_aad_bytes(event: &AuditEvent, key_version: u32) -> [u8; AUDIT_DETAIL_AAD_LEN] {
    let mut w = ArrayWriter::<AUDIT_DETAIL_AAD_LEN>::new();
    w.push_bytes(domain::AUDIT_DETAIL);
    w.push_bytes(event.team_id.as_bytes());
    w.push_bytes(event.event_id.as_bytes());
    w.push_bytes(event.device_id.as_bytes());
    w.push_byte(event.kind.tag());
    w.push_bytes(&key_version.to_be_bytes());
    w.finish()
}

/// AEAD associated data of an audit event's encrypted detail:
/// `AUDIT_DETAIL ‖ team_id ‖ event_id ‖ device_id ‖ kind ‖ key_version`.
pub fn audit_detail_aad(event: &AuditEvent, key_version: u32) -> Vec<u8> {
    audit_detail_aad_bytes(event, key_version).to_vec()
}

/// Bytes an admin device signs for an agent policy:
/// `POLICY ‖ team_id ‖ agent_device_id ‖ signer_device_id ‖ version ‖ signed_at_ms ‖ len32 ‖ name ‖ SHA-256(policy_json)`.
///
/// # Panics
///
/// Panics if `policy.name` exceeds `u32::MAX` bytes.
pub fn policy_signing_bytes(team_id: Uuid, policy: &SignedAgentPolicy) -> Vec<u8> {
    let mut b =
        Vec::with_capacity(domain::POLICY.len() + 16 * 3 + 8 + 8 + 4 + policy.name.len() + 32);
    b.extend_from_slice(domain::POLICY);
    b.extend_from_slice(team_id.as_bytes());
    b.extend_from_slice(policy.agent_device_id.as_bytes());
    b.extend_from_slice(policy.signer_device_id.as_bytes());
    b.extend_from_slice(&policy.version.to_be_bytes());
    b.extend_from_slice(&policy.signed_at.timestamp_millis().to_be_bytes());
    push_str(&mut b, &policy.name);
    b.extend_from_slice(&sha256(policy.policy_json.as_bytes()));
    b
}

/// Byte length of [`relay_aad_bytes`].
pub const RELAY_AAD_LEN: usize = domain::RELAY.len() + 16 * 4 + 1 + 16;

/// Stack-allocated AEAD associated data of a relay message's payload:
/// `RELAY ‖ team_id ‖ message_id ‖ request_id ‖ kind ‖ sender_device_id ‖ created_at_ms ‖ expires_at_ms`.
pub fn relay_aad_bytes(m: &RelayMessage) -> [u8; RELAY_AAD_LEN] {
    let mut w = ArrayWriter::<RELAY_AAD_LEN>::new();
    w.push_bytes(domain::RELAY);
    w.push_bytes(m.team_id.as_bytes());
    w.push_bytes(m.message_id.as_bytes());
    w.push_bytes(m.request_id.as_bytes());
    w.push_byte(m.kind.tag());
    w.push_bytes(m.sender_device_id.as_bytes());
    w.push_bytes(&m.created_at.timestamp_millis().to_be_bytes());
    w.push_bytes(&m.expires_at.timestamp_millis().to_be_bytes());
    w.finish()
}

/// AEAD associated data of a relay message's payload:
/// `RELAY ‖ team_id ‖ message_id ‖ request_id ‖ kind ‖ sender_device_id ‖ created_at_ms ‖ expires_at_ms`.
pub fn relay_aad(m: &RelayMessage) -> Vec<u8> {
    relay_aad_bytes(m).to_vec()
}

/// Byte length of [`relay_wrap_aad_bytes`].
pub const RELAY_WRAP_AAD_LEN: usize = domain::RELAY_WRAP.len() + 32;

/// Stack-allocated AEAD associated data of one wrapped content key:
/// `RELAY_WRAP ‖ message_id ‖ recipient_device_id`.
pub fn relay_wrap_aad_bytes(
    message_id: Uuid,
    recipient_device_id: Uuid,
) -> [u8; RELAY_WRAP_AAD_LEN] {
    let mut w = ArrayWriter::<RELAY_WRAP_AAD_LEN>::new();
    w.push_bytes(domain::RELAY_WRAP);
    w.push_bytes(message_id.as_bytes());
    w.push_bytes(recipient_device_id.as_bytes());
    w.finish()
}

/// AEAD associated data of one wrapped content key: `RELAY_WRAP ‖ message_id ‖ recipient_device_id`.
pub fn relay_wrap_aad(message_id: Uuid, recipient_device_id: Uuid) -> Vec<u8> {
    relay_wrap_aad_bytes(message_id, recipient_device_id).to_vec()
}

/// Bytes the sender device signs for a relay message:
/// `relay_aad ‖ nonce ‖ SHA-256(ciphertext) ‖ SHA-256(recipients)`, where `recipients` is, per
/// recipient in order, `device_id ‖ ephemeral_public ‖ nonce ‖ SHA-256(wrapped_key)`.
/// The `RELAY` domain makes it unusable as any other signature.
pub fn relay_signing_bytes(m: &RelayMessage) -> Vec<u8> {
    let aad = relay_aad_bytes(m);
    let mut b = Vec::with_capacity(RELAY_AAD_LEN + NONCE_LEN + 32 + 32);
    b.extend_from_slice(&aad);
    b.extend_from_slice(m.nonce.as_bytes());
    b.extend_from_slice(&sha256(&m.ciphertext.0));
    let mut r = Sha256::new();
    for rec in &m.recipients {
        r.update(rec.device_id.as_bytes());
        r.update(rec.ephemeral_public.as_bytes());
        r.update(rec.nonce.as_bytes());
        r.update(sha256(&rec.wrapped_key.0));
    }
    b.extend_from_slice(&r.finalize());
    b
}

/// Chain hash of an audit event: `SHA-256(audit_signing_bytes ‖ signature)`.
///
/// Each device keeps its own chain: event `seq = n` carries
/// `prev_hash = audit_event_hash(event n-1)`, and `seq = 0` carries
/// [`AUDIT_GENESIS`]. A gap, reorder or edit breaks the chain.
pub fn audit_event_hash(event: &AuditEvent) -> Hash32 {
    let mut h = Sha256::new();
    write_audit_signing_bytes(&mut h, event);
    h.update(event.signature.as_bytes());
    crate::wire::Fixed(h.finalize().into())
}

/// `prev_hash` of the first event (`seq = 0`) in a device's chain.
pub const AUDIT_GENESIS: Hash32 = crate::wire::Fixed([0u8; 32]);

/// Length of an AES-256-GCM nonce, for implementations sizing buffers.
pub const NONCE_LEN: usize = std::mem::size_of::<Nonce12>();

#[cfg(test)]
#[path = "layout_tests.rs"]
mod tests;
