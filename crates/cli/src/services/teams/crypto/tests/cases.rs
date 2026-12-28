use super::super::*;
use super::id;
use bssh_teams_proto::api::{AuditEvent, AuditKind, RelayKind, RelayMessage, SignedAgentPolicy};
use bssh_teams_proto::wire::Fixed;
use chrono::Utc;
use uuid::Uuid;

fn event() -> AuditEvent {
    AuditEvent {
        event_id: id(6),
        team_id: id(1),
        device_id: id(4),
        seq: 0,
        kind: AuditKind::VaultRead,
        entry_id: Some(id(2)),
        occurred_at: Utc::now(),
        prev_hash: layout::AUDIT_GENESIS,
        signature: Fixed::ZERO,
        actor: None,
        detail: None,
    }
}

#[test]
fn audit_sign_verify_and_tamper() {
    let k = DeviceKeys::generate();
    let mut ev = event();
    sign_audit_event(&mut ev, &k);
    assert!(verify_audit_event(&ev, &k.ed25519_public()).is_ok());
    let mut t = ev.clone();
    t.seq = 1;
    assert!(matches!(
        verify_audit_event(&t, &k.ed25519_public()),
        Err(TeamsCryptoError::BadSignature)
    ));
    let mut t = ev.clone();
    t.signature.0[5] ^= 1;
    assert!(verify_audit_event(&t, &k.ed25519_public()).is_err());
    assert!(verify_audit_event(&ev, &DeviceKeys::generate().ed25519_public()).is_err());
}

#[test]
fn fingerprint_matches_ssh_keygen() {
    // Throwaway key made with `ssh-keygen -t ed25519 -N ''`:
    //   ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAID2tB37Du9D8F2MgJ+MhjpVxo1t0BuUceCkF/3ngwcQS
    //   256 SHA256:SF9WlmfWuKAxL+IE2QnAygAmBz78F4TZDzR549n0G5Q (ED25519)
    let raw = "3dad077ec3bbd0fc17632027e3218e9571a35b7406e51c782905ff79e0c1c412";
    let mut pk = [0u8; 32];
    for (i, b) in pk.iter_mut().enumerate() {
        *b = u8::from_str_radix(&raw[2 * i..2 * i + 2], 16).unwrap();
    }
    assert_eq!(
        fingerprint(&Fixed(pk)),
        "SHA256:SF9WlmfWuKAxL+IE2QnAygAmBz78F4TZDzR549n0G5Q"
    );
}

// An event signed by a pre-AI client (python/RFC 8032 reference, seed [1; 32]).
const OLD_EVENT: &str = r#"{
    "event_id":"06060606-0606-0606-0606-060606060606",
    "team_id":"01010101-0101-0101-0101-010101010101",
    "device_id":"04040404-0404-0404-0404-040404040404",
    "seq":7,"kind":"session_start",
    "entry_id":"02020202-0202-0202-0202-020202020202",
    "occurred_at":"2023-11-14T22:13:20.123Z",
    "prev_hash":"CAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAg=",
    "signature":"rxfVq0KLe2evDDwJi3+L3wfJ3elaQEOv9jRqOaTt2WecUc7YuwjcupTSvqKYLo77/Cn4zekMuwpOuOe+Zdm5Cg=="
}"#;

#[test]
fn pre_ai_audit_event_still_verifies() {
    let ev: AuditEvent = serde_json::from_str(OLD_EVENT).unwrap();
    let pk: PublicKey32 =
        serde_json::from_str("\"iojj3XQJ8ZX9UtstPLpdcspnCb8dlBIb83SIAbQPb1w=\"").unwrap();
    assert!(verify_audit_event(&ev, &pk).is_ok());
    // The same key signs a fresh v1 event identically (Ed25519 is deterministic).
    let keys = DeviceKeys::from_secrets(&[9; 32], &[1; 32]);
    assert_eq!(keys.ed25519_public(), pk);
    let mut again = ev.clone();
    again.signature = Fixed::ZERO;
    sign_audit_event(&mut again, &keys);
    assert_eq!(again.signature, ev.signature);
}

#[test]
fn ai_audit_event_round_trip_and_tamper() {
    let k = DeviceKeys::generate();
    let tk = TeamKey::generate(2);
    let mut ev = event();
    ev.kind = AuditKind::AiCall;
    ev.actor = Some(bssh_teams_proto::api::AuditActor {
        kind: bssh_teams_proto::api::MemberKind::Agent,
        name: "deployer".into(),
        on_behalf_of: None,
    });
    ev.detail = Some(seal_audit_detail(ev.team_id, &tk, &ev, b"{\"cmd\":\"ls\"}").unwrap());
    sign_audit_event(&mut ev, &k);
    assert!(verify_audit_event(&ev, &k.ed25519_public()).is_ok());
    assert_eq!(
        &open_audit_detail(ev.team_id, &tk, &ev).unwrap()[..],
        b"{\"cmd\":\"ls\"}"
    );
    // Swapping the actor breaks the signature.
    let mut t = ev.clone();
    t.actor.as_mut().unwrap().name = "other".into();
    assert!(verify_audit_event(&t, &k.ed25519_public()).is_err());
    // Moving the detail to another event breaks decryption.
    let mut moved = ev.clone();
    moved.event_id = id(9);
    assert!(open_audit_detail(moved.team_id, &tk, &moved).is_err());
    // Another team key can't read it.
    assert!(open_audit_detail(ev.team_id, &TeamKey::generate(2), &ev).is_err());
}

#[test]
fn policy_sign_verify_and_widening_fails() {
    let admin = DeviceKeys::generate();
    let mut p = SignedAgentPolicy {
        agent_device_id: id(5),
        name: "default".into(),
        policy_json: r#"{"profile":"observe"}"#.into(),
        version: 1,
        signed_at: Utc::now(),
        signer_device_id: id(7),
        signature: Fixed::ZERO,
    };
    sign_policy(id(1), &mut p, &admin);
    assert!(verify_policy(id(1), &p, &admin.ed25519_public()).is_ok());
    let mut wide = p.clone();
    wide.policy_json = r#"{"profile":"oncall"}"#.into();
    assert!(verify_policy(id(1), &wide, &admin.ed25519_public()).is_err());
    assert!(verify_policy(id(2), &p, &admin.ed25519_public()).is_err());
    assert!(verify_policy(id(1), &p, &DeviceKeys::generate().ed25519_public()).is_err());
    let mut other_agent = p.clone();
    other_agent.agent_device_id = id(6);
    assert!(verify_policy(id(1), &other_agent, &admin.ed25519_public()).is_err());
}

fn draft(kind: RelayKind) -> RelayDraft {
    RelayDraft {
        team_id: id(1),
        request_id: id(3),
        kind,
        sender_device_id: id(4),
        created_at: Utc::now(),
        expires_at: Utc::now() + chrono::Duration::minutes(5),
    }
}

#[test]
fn relay_round_trip_for_each_recipient_only() {
    let (sender, a1, a2, outsider) = (
        DeviceKeys::generate(),
        DeviceKeys::generate(),
        DeviceKeys::generate(),
        DeviceKeys::generate(),
    );
    let targets = [
        RelayTarget {
            device_id: id(11),
            x25519_public: a1.x25519_public(),
        },
        RelayTarget {
            device_id: id(12),
            x25519_public: a2.x25519_public(),
        },
    ];
    let m = seal_relay(
        &draft(RelayKind::Request),
        b"restart nginx on web-1",
        &targets,
        &sender,
    )
    .unwrap();
    let spk = sender.ed25519_public();
    assert_eq!(
        &open_relay(&m, id(11), &a1, &spk).unwrap()[..],
        b"restart nginx on web-1"
    );
    assert_eq!(
        &open_relay(&m, id(12), &a2, &spk).unwrap()[..],
        b"restart nginx on web-1"
    );
    // Not addressed, or the wrong private key.
    assert!(open_relay(&m, id(13), &outsider, &spk).is_err());
    assert!(open_relay(&m, id(11), &outsider, &spk).is_err());
    // Wrong sender key, tampered ciphertext, changed expiry or kind.
    assert!(open_relay(&m, id(11), &a1, &DeviceKeys::generate().ed25519_public()).is_err());
    for mutate in [
        (|m: &mut RelayMessage| m.ciphertext.0[0] ^= 1) as fn(&mut RelayMessage),
        |m| m.expires_at += chrono::Duration::minutes(30),
        |m| m.kind = RelayKind::Decision,
        |m| m.request_id = Uuid::new_v4(),
        |m| m.recipients[0].wrapped_key.0[0] ^= 1,
    ] {
        let mut t = m.clone();
        mutate(&mut t);
        assert!(open_relay(&t, id(11), &a1, &spk).is_err());
    }
}

#[test]
fn device_secret_bytes_round_trip() {
    let k = DeviceKeys::generate();
    let again = DeviceKeys::from_secret_bytes(&k.to_secret_bytes()[..]).unwrap();
    assert_eq!(k.ed25519_public(), again.ed25519_public());
    assert_eq!(k.x25519_public(), again.x25519_public());
    assert!(DeviceKeys::from_secret_bytes(&[0; 10]).is_err());
}
