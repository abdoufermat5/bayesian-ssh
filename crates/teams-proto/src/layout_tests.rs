use super::*;
use crate::api::AuditKind;
use crate::wire::{Bytes, Fixed};
use chrono::{TimeZone, Utc};

fn id(n: u8) -> Uuid {
    Uuid::from_bytes([n; 16])
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn sample_entry() -> EncryptedEntry {
    EncryptedEntry {
        entry_id: id(2),
        revision: 0,
        base_revision: 5,
        key_version: 3,
        author_device_id: id(4),
        nonce: Fixed([9; 12]),
        ciphertext: Bytes(b"ciphertext".to_vec()),
        signature: Fixed::ZERO,
    }
}

fn sample_event() -> AuditEvent {
    AuditEvent {
        event_id: id(6),
        team_id: id(1),
        device_id: id(4),
        seq: 7,
        kind: AuditKind::SessionStart,
        entry_id: Some(id(2)),
        occurred_at: Utc.timestamp_millis_opt(1_700_000_000_123).unwrap(),
        prev_hash: Fixed([8; 32]),
        signature: Fixed([5; 64]),
        actor: None,
        detail: None,
    }
}

// Golden vectors: if one of these changes, the wire format changed and
// PROTOCOL_VERSION must be bumped.
#[test]
fn entry_aad_layout_is_stable() {
    let aad = entry_aad(id(1), id(2), 5, 3, id(4));
    assert_eq!(aad.len(), domain::ENTRY.len() + 60);
    assert_eq!(
        hex(&aad),
        concat!(
            "627373682d7465616d732f76312f656e74727900",
            "01010101010101010101010101010101",
            "02020202020202020202020202020202",
            "0000000000000005",
            "00000003",
            "04040404040404040404040404040404"
        )
    );
}

#[test]
fn entry_signing_bytes_bind_nonce_and_ciphertext() {
    let e = sample_entry();
    let base = entry_signing_bytes(id(1), &e);
    assert_eq!(base.len(), domain::ENTRY.len() + 60 + 12 + 32);

    let mut other_ct = e.clone();
    other_ct.ciphertext = Bytes(b"tampered!!".to_vec());
    assert_ne!(base, entry_signing_bytes(id(1), &other_ct));

    // The server-assigned revision is not signed: it's set after signing.
    let mut assigned = e.clone();
    assigned.revision = 42;
    assert_eq!(base, entry_signing_bytes(id(1), &assigned));

    assert_ne!(base, entry_signing_bytes(id(9), &e), "team id is bound");
}

#[test]
fn audit_layout_is_stable_and_chains() {
    let ev = sample_event();
    let bytes = audit_signing_bytes(&ev);
    assert_eq!(bytes.len(), domain::AUDIT.len() + 16 * 4 + 8 + 1 + 8 + 32);
    assert_eq!(
        bytes[domain::AUDIT.len() + 48 + 8],
        AuditKind::SessionStart.tag()
    );

    let h = audit_event_hash(&ev);
    let mut resigned = ev.clone();
    resigned.signature = Fixed([6; 64]);
    assert_ne!(
        h,
        audit_event_hash(&resigned),
        "signature is part of the chain"
    );
}

#[test]
fn domains_are_distinct() {
    let all = [
        domain::ENTRY,
        domain::KEY_WRAP,
        domain::AUDIT,
        domain::AUTH,
        domain::AUDIT_V2,
        domain::AUDIT_DETAIL,
        domain::POLICY,
        domain::RELAY,
        domain::RELAY_WRAP,
    ];
    for (i, a) in all.iter().enumerate() {
        for b in &all[i + 1..] {
            assert!(!a.starts_with(b) && !b.starts_with(a));
        }
    }
}

#[test]
fn v1_audit_layout_is_frozen_for_old_events() {
    // Hand-built per the PROTOCOL.md v1 layout: an event signed before
    // bssh AI must produce exactly these bytes forever.
    let ev = sample_event();
    let mut want = Vec::new();
    want.extend_from_slice(b"bssh-teams/v1/audit\0");
    want.extend_from_slice(&[1; 16]);
    want.extend_from_slice(&[6; 16]);
    want.extend_from_slice(&[4; 16]);
    want.extend_from_slice(&7u64.to_be_bytes());
    want.push(1);
    want.extend_from_slice(&[2; 16]);
    want.extend_from_slice(&1_700_000_000_123i64.to_be_bytes());
    want.extend_from_slice(&[8; 32]);
    assert_eq!(audit_signing_bytes(&ev), want);
    assert!(audit_is_v1(&ev));
}

#[test]
fn ai_events_use_v2_and_bind_actor_and_detail() {
    use crate::api::{AuditActor, AuditDetail, MemberKind};
    let mut ev = sample_event();
    ev.kind = AuditKind::AiCall;
    let bare = audit_signing_bytes(&ev);
    assert!(bare.starts_with(domain::AUDIT_V2));
    assert!(!audit_is_v1(&ev));

    let mut with_actor = ev.clone();
    with_actor.actor = Some(AuditActor {
        kind: MemberKind::Agent,
        name: "deployer".into(),
        on_behalf_of: None,
    });
    assert_ne!(bare, audit_signing_bytes(&with_actor));
    let mut other = with_actor.clone();
    other.actor.as_mut().unwrap().on_behalf_of = Some("alice".into());
    assert_ne!(
        audit_signing_bytes(&with_actor),
        audit_signing_bytes(&other)
    );

    let mut with_detail = with_actor.clone();
    with_detail.detail = Some(AuditDetail {
        key_version: 1,
        nonce: Fixed([3; 12]),
        ciphertext: Bytes(b"x".to_vec()),
    });
    assert_ne!(
        audit_signing_bytes(&with_actor),
        audit_signing_bytes(&with_detail)
    );
    let mut tampered = with_detail.clone();
    tampered.detail.as_mut().unwrap().ciphertext = Bytes(b"y".to_vec());
    assert_ne!(
        audit_signing_bytes(&with_detail),
        audit_signing_bytes(&tampered)
    );

    // An old kind that gains an actor moves to v2.
    let mut old_kind = sample_event();
    old_kind.actor = with_actor.actor.clone();
    assert!(audit_signing_bytes(&old_kind).starts_with(domain::AUDIT_V2));
}

#[test]
fn relay_signature_binds_every_field() {
    use crate::api::{RelayKind, RelayRecipient};
    let m = RelayMessage {
        message_id: id(1),
        team_id: id(2),
        request_id: id(3),
        kind: RelayKind::Request,
        sender_device_id: id(4),
        created_at: Utc.timestamp_millis_opt(1_700_000_000_000).unwrap(),
        expires_at: Utc.timestamp_millis_opt(1_700_000_600_000).unwrap(),
        nonce: Fixed([1; 12]),
        ciphertext: Bytes(b"ct".to_vec()),
        recipients: vec![RelayRecipient {
            device_id: id(5),
            ephemeral_public: Fixed([2; 32]),
            nonce: Fixed([3; 12]),
            wrapped_key: Bytes(b"wk".to_vec()),
        }],
        signature: Fixed::ZERO,
    };
    let base = relay_signing_bytes(&m);
    let mut v = m.clone();
    v.kind = RelayKind::Decision;
    assert_ne!(base, relay_signing_bytes(&v));
    let mut v = m.clone();
    v.expires_at += chrono::Duration::seconds(1);
    assert_ne!(base, relay_signing_bytes(&v));
    let mut v = m.clone();
    v.recipients[0].wrapped_key = Bytes(b"zz".to_vec());
    assert_ne!(base, relay_signing_bytes(&v));
    let mut v = m.clone();
    v.recipients.push(v.recipients[0].clone());
    assert_ne!(base, relay_signing_bytes(&v));
    let mut v = m.clone();
    v.ciphertext = Bytes(b"cx".to_vec());
    assert_ne!(base, relay_signing_bytes(&v));
    assert_ne!(relay_aad(&m), relay_wrap_aad(id(1), id(5)));
}

#[test]
fn key_wrap_aad_and_signing_bytes_bind_all_fields() {
    let aad = key_wrap_aad(id(1), 4, id(2), id(3));
    assert_eq!(aad.len(), domain::KEY_WRAP.len() + 16 * 3 + 4);
    assert!(aad.starts_with(domain::KEY_WRAP));
    assert_ne!(aad, key_wrap_aad(id(9), 4, id(2), id(3)));
    assert_ne!(aad, key_wrap_aad(id(1), 5, id(2), id(3)));
    assert_ne!(aad, key_wrap_aad(id(1), 4, id(9), id(3)));
    assert_ne!(aad, key_wrap_aad(id(1), 4, id(2), id(9)));

    let key = WrappedKey {
        team_id: id(1),
        key_version: 4,
        recipient_device_id: id(2),
        wrapping_device_id: id(3),
        ephemeral_public: Fixed([10; 32]),
        nonce: Fixed([11; 12]),
        ciphertext: Bytes(b"wrapped-team-key".to_vec()),
        signature: Fixed::ZERO,
    };
    let base = key_wrap_signing_bytes(&key);
    assert_eq!(base.len(), aad.len() + 32 + 12 + 32);
    assert!(base.starts_with(&aad));

    let mut other = key.clone();
    other.ephemeral_public = Fixed([12; 32]);
    assert_ne!(base, key_wrap_signing_bytes(&other));

    let mut other = key.clone();
    other.nonce = Fixed([13; 12]);
    assert_ne!(base, key_wrap_signing_bytes(&other));

    let mut other = key.clone();
    other.ciphertext = Bytes(b"tampered".to_vec());
    assert_ne!(base, key_wrap_signing_bytes(&other));
}

#[test]
fn auth_signing_bytes_bind_challenge_device_and_nonce() {
    let nonce = Fixed([0xab; 32]);
    let base = auth_signing_bytes(id(1), id(2), &nonce);
    assert_eq!(base.len(), domain::AUTH.len() + 16 + 16 + 32);
    assert!(base.starts_with(domain::AUTH));
    assert_ne!(base, auth_signing_bytes(id(9), id(2), &nonce));
    assert_ne!(base, auth_signing_bytes(id(1), id(9), &nonce));
    assert_ne!(base, auth_signing_bytes(id(1), id(2), &Fixed([0xcd; 32])));
}

#[test]
fn audit_detail_aad_binds_event_and_key_version() {
    let ev = sample_event();
    let base = audit_detail_aad(&ev, 2);
    assert_eq!(base.len(), domain::AUDIT_DETAIL.len() + 16 * 3 + 1 + 4);
    assert!(base.starts_with(domain::AUDIT_DETAIL));
    assert_ne!(base, audit_detail_aad(&ev, 3));

    let mut other = ev.clone();
    other.kind = AuditKind::AiCall;
    assert_ne!(base, audit_detail_aad(&other, 2));

    let mut other = ev.clone();
    other.event_id = id(9);
    assert_ne!(base, audit_detail_aad(&other, 2));
}

#[test]
fn policy_signing_bytes_bind_every_field() {
    let policy = SignedAgentPolicy {
        agent_device_id: id(2),
        signer_device_id: id(3),
        version: 1,
        signed_at: Utc.timestamp_millis_opt(1_700_000_000_000).unwrap(),
        name: "deployer".into(),
        policy_json: r#"{"allow":["status"]}"#.into(),
        signature: Fixed::ZERO,
    };
    let base = policy_signing_bytes(id(1), &policy);
    assert!(base.starts_with(domain::POLICY));
    assert_ne!(base, policy_signing_bytes(id(9), &policy));

    let mut other = policy.clone();
    other.version = 2;
    assert_ne!(base, policy_signing_bytes(id(1), &other));

    let mut other = policy.clone();
    other.name = "observer".into();
    assert_ne!(base, policy_signing_bytes(id(1), &other));

    let mut other = policy.clone();
    other.policy_json = r#"{"allow":["*"]}"#.into();
    assert_ne!(base, policy_signing_bytes(id(1), &other));

    let mut other = policy.clone();
    other.signed_at += chrono::Duration::seconds(1);
    assert_ne!(base, policy_signing_bytes(id(1), &other));
}

#[test]
fn streaming_audit_event_hash_matches_materialized_signing_bytes() {
    use crate::api::{AuditActor, AuditDetail, MemberKind};

    let v1 = sample_event();
    let mut v2_full = sample_event();
    v2_full.kind = AuditKind::AiCall;
    v2_full.actor = Some(AuditActor {
        kind: MemberKind::Agent,
        name: "ops-agent-with-a-very-long-name-to-exceed-default-slack".into(),
        on_behalf_of: Some("alice@example.com".into()),
    });
    v2_full.detail = Some(AuditDetail {
        key_version: 7,
        nonce: Fixed([0x42; 12]),
        ciphertext: Bytes(b"encrypted-audit-detail-payload".to_vec()),
    });

    let mut v2_no_obo = v2_full.clone();
    v2_no_obo.actor.as_mut().unwrap().on_behalf_of = None;
    v2_no_obo.detail = None;

    for ev in [v1, v2_full, v2_no_obo] {
        let materialized = audit_signing_bytes(&ev);
        assert_eq!(
            materialized.len(),
            materialized.capacity(),
            "audit_signing_bytes should pre-size without reallocation"
        );
        let mut h = Sha256::new();
        h.update(&materialized);
        h.update(ev.signature.as_bytes());
        let expected = Fixed(h.finalize().into());
        assert_eq!(audit_event_hash(&ev), expected);
    }
}

#[test]
fn fixed_array_layouts_and_exact_capacities_match() {
    let e = sample_entry();
    assert_eq!(
        entry_aad_bytes(
            id(1),
            e.entry_id,
            e.base_revision,
            e.key_version,
            e.author_device_id
        )
        .as_slice(),
        entry_aad(
            id(1),
            e.entry_id,
            e.base_revision,
            e.key_version,
            e.author_device_id
        )
        .as_slice()
    );
    let es = entry_signing_bytes(id(1), &e);
    assert_eq!(es.len(), es.capacity());

    let kw = WrappedKey {
        team_id: id(1),
        key_version: 4,
        recipient_device_id: id(2),
        wrapping_device_id: id(3),
        ephemeral_public: Fixed([10; 32]),
        nonce: Fixed([11; 12]),
        ciphertext: Bytes(b"wrapped".to_vec()),
        signature: Fixed::ZERO,
    };
    assert_eq!(
        key_wrap_aad_bytes(
            kw.team_id,
            kw.key_version,
            kw.recipient_device_id,
            kw.wrapping_device_id
        )
        .as_slice(),
        key_wrap_aad(
            kw.team_id,
            kw.key_version,
            kw.recipient_device_id,
            kw.wrapping_device_id
        )
        .as_slice()
    );
    let kws = key_wrap_signing_bytes(&kw);
    assert_eq!(kws.len(), kws.capacity());

    let nonce = Fixed([0xab; 32]);
    assert_eq!(
        auth_signing_bytes_array(id(1), id(2), &nonce).as_slice(),
        auth_signing_bytes(id(1), id(2), &nonce).as_slice()
    );

    let ev = sample_event();
    assert_eq!(
        audit_detail_aad_bytes(&ev, 2).as_slice(),
        audit_detail_aad(&ev, 2).as_slice()
    );
    assert_eq!(
        relay_wrap_aad_bytes(id(1), id(2)).as_slice(),
        relay_wrap_aad(id(1), id(2)).as_slice()
    );
}
