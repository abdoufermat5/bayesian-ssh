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
