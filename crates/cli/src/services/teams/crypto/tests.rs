use super::*;
use bssh_teams_proto::api::{
    AuditEvent, AuditKind, ConnectionRecord, DeviceInfo, EncryptedEntry, RelayKind, RelayMessage,
    SignedAgentPolicy, VaultPayload, WrappedKey,
};
use bssh_teams_proto::wire::{Bytes, Fixed};
use chrono::Utc;
use uuid::Uuid;
use x25519_dalek::PublicKey as XPublic;

type Mutation<T> = (&'static str, Box<dyn Fn(&mut T)>);

fn id(n: u8) -> Uuid {
    Uuid::from_bytes([n; 16])
}

fn payload() -> VaultPayload {
    VaultPayload::Connection(ConnectionRecord {
        name: "prod".into(),
        host: "10.0.0.1".into(),
        user: "root".into(),
        port: 22,
        bastion: None,
        bastion_user: None,
        use_kerberos: false,
        tags: vec!["a".into()],
        notes: Some("n".into()),
    })
}

fn info(id: Uuid, keys: &DeviceKeys) -> DeviceInfo {
    DeviceInfo {
        device_id: id,
        account_id: Uuid::nil(),
        name: "d".into(),
        x25519_public: keys.x25519_public(),
        ed25519_public: keys.ed25519_public(),
        created_at: Utc::now(),
        revoked_at: None,
    }
}

struct Fx {
    admin: DeviceKeys,
    author: DeviceKeys,
    key: TeamKey,
    entry: EncryptedEntry,
}

fn fx() -> Fx {
    let author = DeviceKeys::generate();
    let key = TeamKey::generate(3);
    let entry = seal_entry(id(1), &key, id(2), 5, id(4), &author, &payload()).unwrap();
    Fx {
        admin: DeviceKeys::generate(),
        author,
        key,
        entry,
    }
}

fn open(f: &Fx, e: &EncryptedEntry) -> Result<VaultPayload> {
    open_entry(id(1), &f.key, e, &f.author.ed25519_public())
}

#[test]
fn seal_open_round_trip() {
    let f = fx();
    assert_eq!(f.entry.revision, 0);
    assert_eq!(open(&f, &f.entry).unwrap(), payload());
}

#[test]
fn seals_use_fresh_nonces() {
    let f = fx();
    let e2 = seal_entry(id(1), &f.key, id(2), 5, id(4), &f.author, &payload()).unwrap();
    assert_ne!(f.entry.nonce, e2.nonce);
    assert_ne!(f.entry.ciphertext, e2.ciphertext);
}

#[test]
fn entry_tamper_each_field_fails() {
    let f = fx();
    let muts: Vec<Mutation<EncryptedEntry>> = vec![
        ("ciphertext", Box::new(|e| e.ciphertext.0[0] ^= 1)),
        ("nonce", Box::new(|e| e.nonce.0[0] ^= 1)),
        ("base_revision", Box::new(|e| e.base_revision += 1)),
        ("key_version", Box::new(|e| e.key_version += 1)),
        ("author_device_id", Box::new(|e| e.author_device_id = id(9))),
        ("entry_id", Box::new(|e| e.entry_id = id(9))),
        ("signature", Box::new(|e| e.signature.0[0] ^= 1)),
    ];
    for (name, m) in muts {
        let mut e = f.entry.clone();
        m(&mut e);
        assert!(open(&f, &e).is_err(), "tampered {name} was accepted");
    }
    // Server-assigned revision is not signed and must not matter.
    let mut e = f.entry.clone();
    e.revision = 99;
    assert!(open(&f, &e).is_ok());
}

#[test]
fn entry_wrong_team_id_signer_and_key() {
    let f = fx();
    assert!(matches!(
        open_entry(id(9), &f.key, &f.entry, &f.author.ed25519_public()),
        Err(TeamsCryptoError::BadSignature)
    ));
    assert!(matches!(
        open_entry(id(1), &f.key, &f.entry, &f.admin.ed25519_public()),
        Err(TeamsCryptoError::BadSignature)
    ));
    let other = TeamKey::generate(3);
    assert!(matches!(
        open_entry(id(1), &other, &f.entry, &f.author.ed25519_public()),
        Err(TeamsCryptoError::Decrypt)
    ));
    let wrong_version = TeamKey::generate(4);
    assert!(matches!(
        open_entry(id(1), &wrong_version, &f.entry, &f.author.ed25519_public()),
        Err(TeamsCryptoError::Malformed(_))
    ));
}

#[test]
fn entry_signed_with_tampered_ciphertext_by_attacker_fails_decrypt() {
    // A validly signed entry whose ciphertext was swapped for another key's
    // output must still fail the AEAD check.
    let f = fx();
    let other = TeamKey::generate(3);
    let forged = seal_entry(id(1), &other, id(2), 5, id(4), &f.author, &payload()).unwrap();
    assert!(matches!(open(&f, &forged), Err(TeamsCryptoError::Decrypt)));
}

fn wrapped_fx() -> (DeviceKeys, DeviceKeys, TeamKey, WrappedKey) {
    let admin = DeviceKeys::generate();
    let me = DeviceKeys::generate();
    let key = TeamKey::generate(2);
    let w = wrap_team_key(id(1), &key, &info(id(5), &me), id(6), &admin).unwrap();
    (admin, me, key, w)
}

#[test]
fn wrap_unwrap_round_trip() {
    let (admin, me, key, w) = wrapped_fx();
    let got = unwrap_team_key(&w, &me, &admin.ed25519_public()).unwrap();
    assert_eq!(got.key_version(), 2);
    // Same key: an entry sealed with one opens with the other.
    let author = DeviceKeys::generate();
    let e = seal_entry(id(1), &key, id(2), 0, id(4), &author, &payload()).unwrap();
    assert_eq!(
        open_entry(id(1), &got, &e, &author.ed25519_public()).unwrap(),
        payload()
    );
}

#[test]
fn wrap_tamper_each_field_fails() {
    let (admin, me, _key, w) = wrapped_fx();
    let muts: Vec<Mutation<WrappedKey>> = vec![
        ("ciphertext", Box::new(|w| w.ciphertext.0[0] ^= 1)),
        ("nonce", Box::new(|w| w.nonce.0[0] ^= 1)),
        ("key_version", Box::new(|w| w.key_version += 1)),
        ("team_id", Box::new(|w| w.team_id = id(9))),
        (
            "recipient_device_id",
            Box::new(|w| w.recipient_device_id = id(9)),
        ),
        (
            "wrapping_device_id",
            Box::new(|w| w.wrapping_device_id = id(9)),
        ),
        (
            "ephemeral_public",
            Box::new(|w| w.ephemeral_public.0[0] ^= 1),
        ),
        ("signature", Box::new(|w| w.signature.0[0] ^= 1)),
    ];
    for (name, m) in muts {
        let mut t = w.clone();
        m(&mut t);
        assert!(
            unwrap_team_key(&t, &me, &admin.ed25519_public()).is_err(),
            "tampered {name} was accepted"
        );
    }
}

#[test]
fn aead_binds_wrap_aad_even_if_resigned() {
    // A pinned admin re-signing altered ids still can't make the AEAD pass.
    let (admin, me, _key, w) = wrapped_fx();
    let mut t = w.clone();
    t.recipient_device_id = id(9);
    t.signature = admin.sign(&layout::key_wrap_signing_bytes(&t));
    assert!(matches!(
        unwrap_team_key(&t, &me, &admin.ed25519_public()),
        Err(TeamsCryptoError::Decrypt)
    ));
}

#[test]
fn unwrap_rejects_untrusted_signer_and_wrong_recipient() {
    let (_admin, me, _key, w) = wrapped_fx();
    let other = DeviceKeys::generate();
    assert!(matches!(
        unwrap_team_key(&w, &me, &other.ed25519_public()),
        Err(TeamsCryptoError::UntrustedSigner)
    ));
    let (admin, _me, _k, w2) = wrapped_fx();
    let stranger = DeviceKeys::generate();
    assert!(matches!(
        unwrap_team_key(&w2, &stranger, &admin.ed25519_public()),
        Err(TeamsCryptoError::Decrypt)
    ));
    // Garbage pinned key is untrusted, not a panic.
    assert!(matches!(
        unwrap_team_key(&w, &me, &Fixed([0xff; 32])),
        Err(TeamsCryptoError::UntrustedSigner)
    ));
}

#[test]
fn unwrap_requires_32_byte_plaintext() {
    let (admin, me, _key, w) = wrapped_fx();
    let eph_pub = XPublic::from(*w.ephemeral_public.as_bytes());
    let shared = me.x25519.diffie_hellman(&eph_pub);
    let wk = wrap_key(&shared, eph_pub.as_bytes(), &me.x25519_public().0).unwrap();
    let aad = layout::key_wrap_aad(
        w.team_id,
        w.key_version,
        w.recipient_device_id,
        w.wrapping_device_id,
    );
    let mut t = w.clone();
    t.ciphertext = Bytes(aes_encrypt(&wk, &t.nonce.0, &[7u8; 31], &aad).unwrap());
    t.signature = admin.sign(&layout::key_wrap_signing_bytes(&t));
    assert!(matches!(
        unwrap_team_key(&t, &me, &admin.ed25519_public()),
        Err(TeamsCryptoError::Malformed(_))
    ));
}

#[test]
fn low_order_recipient_is_weak_key() {
    let admin = DeviceKeys::generate();
    let mut recipient = info(id(5), &DeviceKeys::generate());
    recipient.x25519_public = Fixed([0u8; 32]);
    assert!(matches!(
        wrap_team_key(id(1), &TeamKey::generate(1), &recipient, id(6), &admin),
        Err(TeamsCryptoError::WeakKey)
    ));
    // Low-order ephemeral point on the unwrap side.
    let (admin, me, _k, w) = wrapped_fx();
    let mut t = w.clone();
    t.ephemeral_public = Fixed([0u8; 32]);
    t.signature = admin.sign(&layout::key_wrap_signing_bytes(&t));
    assert!(matches!(
        unwrap_team_key(&t, &me, &admin.ed25519_public()),
        Err(TeamsCryptoError::WeakKey)
    ));
}

#[test]
fn device_keys_seal_unseal() {
    let k = DeviceKeys::generate();
    let sealed = k.seal("correct horse").unwrap();
    let back = DeviceKeys::unseal(&sealed, "correct horse").unwrap();
    assert_eq!(back.ed25519_public(), k.ed25519_public());
    assert_eq!(back.x25519_public(), k.x25519_public());
    assert!(matches!(
        DeviceKeys::unseal(&sealed, "wrong"),
        Err(TeamsCryptoError::Sealed(_))
    ));
    assert!(matches!(
        DeviceKeys::unseal(b"junk", "correct horse"),
        Err(TeamsCryptoError::Sealed(_))
    ));
    assert_eq!(format!("{k:?}"), "DeviceKeys(<redacted>)");
    let nd = k.to_new_device("laptop");
    assert_eq!(nd.name, "laptop");
    assert_eq!(nd.ed25519_public, k.ed25519_public());
}

#[test]
fn auth_challenge_signature_verifies() {
    let k = DeviceKeys::generate();
    let nonce = Fixed([3u8; 32]);
    let sig = k.sign_auth_challenge(id(1), id(2), &nonce);
    let bytes = layout::auth_signing_bytes(id(1), id(2), &nonce);
    assert!(verify(&k.ed25519_public(), &bytes, &sig));
    assert!(!verify(
        &k.ed25519_public(),
        &layout::auth_signing_bytes(id(1), id(3), &nonce),
        &sig
    ));
}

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
