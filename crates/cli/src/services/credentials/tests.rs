use super::vault::cache_passphrase;
use super::*;

#[test]
fn encrypted_credential_roundtrip_is_route_bound_and_removable() {
    let temp = tempfile::tempdir().unwrap();
    let store = CredentialStore {
        dir: temp.path().join("credentials"),
    };
    cache_passphrase(&store.dir, "vault-pass");

    let conn = Connection::new("web".into(), "web.example".into(), "alice".into(), 22);
    store
        .set_password(&conn, Zeroizing::new("s3cret-target".into()))
        .unwrap();

    let path = store.path_for(conn.id);
    assert!(path.is_file());
    let raw = std::fs::read(&path).unwrap();
    assert!(
        !raw.windows(b"s3cret-target".len())
            .any(|w| w == b"s3cret-target")
    );
    assert_eq!(
        store.password_for(&conn, false).unwrap().unwrap().as_str(),
        "s3cret-target"
    );

    store
        .set_bastion_password(&conn, Zeroizing::new("jump-secret".into()))
        .unwrap();
    let record = store
        .load_for_route(conn.id, &RouteValues::of(&conn), false)
        .unwrap()
        .unwrap();
    assert_eq!(record.password.unwrap().as_str(), "s3cret-target");
    assert_eq!(record.bastion_password.unwrap().as_str(), "jump-secret");

    let mut moved = conn.clone();
    moved.host = "other.example".into();
    assert!(store.password_for(&moved, false).unwrap().is_none());

    store
        .set_password(&moved, Zeroizing::new("new-secret".into()))
        .unwrap();
    let record = store
        .load_for_route(moved.id, &RouteValues::of(&moved), false)
        .unwrap()
        .unwrap();
    assert_eq!(record.password.unwrap().as_str(), "new-secret");
    assert!(record.bastion_password.is_none());

    assert!(store.remove(conn.id).unwrap());
    assert!(!store.remove(conn.id).unwrap());
    assert!(store.password_for(&moved, false).unwrap().is_none());
}

fn env_passphrase_is_set() -> bool {
    vault::env_passphrase().is_some()
}

#[test]
fn credentials_locked_vault_is_distinct_from_missing_credential() {
    let temp = tempfile::tempdir().unwrap();
    let store = CredentialStore {
        dir: temp.path().join("credentials"),
    };
    let conn = Connection::new("web".into(), "web.example".into(), "alice".into(), 22);

    assert!(store.password_for(&conn, false).unwrap().is_none());
    assert!(!store.has_credential(conn.id));

    cache_passphrase(&store.dir, "vault-pass");
    store
        .set_password(&conn, Zeroizing::new("s3cret-target".into()))
        .unwrap();
    store.lock();

    if env_passphrase_is_set() {
        assert!(store.is_unlocked());
        return;
    }

    assert!(store.vault_is_locked());
    let err = store.password_for(&conn, false).unwrap_err().to_string();
    assert_eq!(err, VAULT_LOCKED_ERROR);

    store.unlock("vault-pass").unwrap();
    assert!(store.is_unlocked());
    assert_eq!(
        store.password_for(&conn, false).unwrap().unwrap().as_str(),
        "s3cret-target"
    );

    store.lock();
    assert!(store.vault_is_locked());
    assert!(store.unlock("wrong-pass").is_err());
    assert!(store.vault_is_locked());
}

#[test]
fn credential_store_caches_decrypts_and_invalidates_on_write_lock_and_remove() {
    let temp = tempfile::tempdir().unwrap();
    let store = CredentialStore {
        dir: temp.path().join("credentials"),
    };
    cache_passphrase(&store.dir, "vault-pass");

    let mut conn = Connection::new("app".into(), "app.example".into(), "deploy".into(), 22);
    conn.bastion = Some("jump.example".into());
    store
        .set_password(&conn, Zeroizing::new("target-pw".into()))
        .unwrap();
    store
        .set_bastion_password(&conn, Zeroizing::new("bastion-pw".into()))
        .unwrap();

    let path = store.path_for(conn.id);
    let before = cache::CREDENTIAL_CACHE.decrypts_of(&path);

    // Cold read decrypts once; subsequent lookups hit the in-process cache.
    let rec = store.credential_for(&conn, false).unwrap().unwrap();
    assert_eq!(rec.password.unwrap().as_str(), "target-pw");
    assert_eq!(rec.bastion_password.unwrap().as_str(), "bastion-pw");
    assert_eq!(cache::CREDENTIAL_CACHE.decrypts_of(&path), before + 1);

    assert_eq!(
        store.password_for(&conn, false).unwrap().unwrap().as_str(),
        "target-pw"
    );
    assert_eq!(
        store
            .bastion_password_for(&conn, false)
            .unwrap()
            .unwrap()
            .as_str(),
        "bastion-pw"
    );
    assert_eq!(cache::CREDENTIAL_CACHE.decrypts_of(&path), before + 1);

    // Locking invalidates cached plaintext for this store directory.
    store.lock();
    if !env_passphrase_is_set() {
        store.unlock("vault-pass").unwrap();
        assert_eq!(cache::CREDENTIAL_CACHE.decrypts_of(&path), before + 2);
    }

    // Overwriting invalidates the path and serves the updated value.
    store
        .set_password(&conn, Zeroizing::new("rotated-pw".into()))
        .unwrap();
    let after_write = cache::CREDENTIAL_CACHE.decrypts_of(&path);
    assert_eq!(
        store.password_for(&conn, false).unwrap().unwrap().as_str(),
        "rotated-pw"
    );
    assert_eq!(cache::CREDENTIAL_CACHE.decrypts_of(&path), after_write + 1);

    // Removing deletes file and evicts cache entry.
    assert!(store.remove(conn.id).unwrap());
    assert!(store.credential_for(&conn, false).unwrap().is_none());
}
