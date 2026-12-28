use super::*;
use bssh_teams_proto::api::AuditKind;
use bssh_teams_proto::layout::AUDIT_GENESIS;
use bssh_teams_proto::wire::Bytes;

fn store() -> (tempfile::TempDir, TeamsStore, Uuid) {
    let dir = tempfile::tempdir().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("t.db"),
        ..Default::default()
    };
    let store = TeamsStore::open(&config).unwrap();
    let team = Uuid::new_v4();
    store
        .upsert_team(&TeamLocal {
            team_id: team,
            server_url: "https://teams.example.com".into(),
            account_id: Uuid::new_v4(),
            device_id: Uuid::new_v4(),
            trust_root_ed25519: Fixed([3u8; 32]),
            last_pulled_revision: 0,
            created_at: Utc::now(),
        })
        .unwrap();
    (dir, store, team)
}

fn entry(id: Uuid, revision: u64, base: u64, ct: u8) -> EncryptedEntry {
    EncryptedEntry {
        entry_id: id,
        revision,
        base_revision: base,
        key_version: 1,
        author_device_id: Uuid::nil(),
        nonce: Fixed([ct; 12]),
        ciphertext: Bytes(vec![ct; 8]),
        signature: Fixed([ct; 64]),
    }
}

#[test]
fn team_round_trips_and_wrapped_keys_are_stored_verbatim() {
    let (_d, store, team) = store();
    let t = store.team(team).unwrap().unwrap();
    assert_eq!(t.trust_root_ed25519, Fixed([3u8; 32]));
    assert_eq!(t.server_url, "https://teams.example.com");

    let wk = WrappedKey {
        team_id: team,
        key_version: 1,
        recipient_device_id: Uuid::new_v4(),
        wrapping_device_id: Uuid::new_v4(),
        ephemeral_public: Fixed([1u8; 32]),
        nonce: Fixed([2u8; 12]),
        ciphertext: Bytes(vec![7; 48]),
        signature: Fixed([4u8; 64]),
    };
    store
        .save_wrapped_keys(team, std::slice::from_ref(&wk))
        .unwrap();
    assert_eq!(store.wrapped_keys(team).unwrap(), vec![wk.clone()]);

    let mut foreign = wk;
    foreign.team_id = Uuid::new_v4();
    assert!(store.save_wrapped_keys(team, &[foreign]).is_err());
}

#[test]
fn highest_revision_wins_and_cursor_advances() {
    let (_d, store, team) = store();
    let id = Uuid::new_v4();
    let n = store
        .apply_pulled(team, &[entry(id, 5, 4, 5), entry(id, 3, 0, 3)], 5)
        .unwrap();
    assert_eq!(n, 2, "sorted ascending: both applied in turn");
    assert_eq!(store.entry(team, id).unwrap().unwrap().revision, 5);
    assert_eq!(store.last_pulled_revision(team).unwrap(), 5);
    // An older copy never overwrites a newer one.
    assert_eq!(
        store.apply_pulled(team, &[entry(id, 4, 3, 4)], 4).unwrap(),
        0
    );
    assert_eq!(store.entry(team, id).unwrap().unwrap().revision, 5);
    assert_eq!(store.last_pulled_revision(team).unwrap(), 5);
}

#[test]
fn outbox_keeps_one_row_per_entry_and_removes_exactly() {
    let (_d, store, team) = store();
    let id = Uuid::new_v4();
    store.queue_outbox(team, &entry(id, 0, 0, 1)).unwrap();
    store.queue_outbox(team, &entry(id, 0, 2, 2)).unwrap();
    let rows = store.outbox(team).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].entry.base_revision, 2);
    // A stale snapshot does not remove a newer edit.
    let stale = serde_json::to_string(&entry(id, 0, 0, 1)).unwrap();
    assert!(!store.remove_outbox_exact(team, id, &stale).unwrap());
    assert!(
        store
            .remove_outbox_exact(team, id, &rows[0].sealed_json)
            .unwrap()
    );
    assert!(store.outbox(team).unwrap().is_empty());
}

#[test]
fn audit_chain_survives_reopen() {
    use crate::services::teams::sync::testutil::FakeCodec;
    let dir = tempfile::tempdir().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("t.db"),
        ..Default::default()
    };
    let team = Uuid::new_v4();
    let codec = FakeCodec::new(Uuid::new_v4());
    {
        let s = TeamsStore::open(&config).unwrap();
        s.append_audit_event(team, &codec, AuditKind::SessionStart, None)
            .unwrap();
    }
    let s = TeamsStore::open(&config).unwrap();
    let e = s
        .append_audit_event(team, &codec, AuditKind::SessionEnd, None)
        .unwrap();
    assert_eq!(e.seq, 1);
    assert_ne!(e.prev_hash, AUDIT_GENESIS);
}

#[test]
fn accept_wrapped_keys_enforces_checks_and_never_overwrites() {
    use crate::services::teams::codec::KeyCheckError;
    let (_d, store, team) = store();
    let me = Uuid::new_v4();
    let mk = |v: u32, tag: u8, dev: Uuid| WrappedKey {
        team_id: team,
        key_version: v,
        recipient_device_id: dev,
        wrapping_device_id: Uuid::nil(),
        ephemeral_public: Fixed([tag; 32]),
        nonce: Fixed([tag; 12]),
        ciphertext: Bytes(vec![tag; 48]),
        signature: Fixed([tag; 64]),
    };
    assert_eq!(
        store
            .accept_wrapped_keys(team, me, &[mk(1, 1, me), mk(2, 2, me)], Some(2))
            .unwrap(),
        2
    );
    let kind = |r: Result<usize>| r.unwrap_err().downcast::<KeyCheckError>().unwrap();
    assert_eq!(
        kind(store.accept_wrapped_keys(team, me, &[mk(2, 9, me)], None)),
        KeyCheckError::ConflictsWithStored(2)
    );
    assert_eq!(
        kind(store.accept_wrapped_keys(team, me, &[mk(3, 3, Uuid::new_v4())], None)),
        KeyCheckError::WrongRecipient(3)
    );
    // Re-delivery is idempotent; the stored wraps are unchanged.
    assert_eq!(
        store
            .accept_wrapped_keys(team, me, &[mk(1, 1, me)], None)
            .unwrap(),
        0
    );
    assert_eq!(store.wrapped_keys(team).unwrap().len(), 2);
}
