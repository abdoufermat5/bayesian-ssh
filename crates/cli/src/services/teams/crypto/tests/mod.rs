use super::*;
use bssh_teams_proto::api::{
    ConnectionRecord, DeviceInfo, EncryptedEntry, VaultPayload, WrappedKey,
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

mod cases;
