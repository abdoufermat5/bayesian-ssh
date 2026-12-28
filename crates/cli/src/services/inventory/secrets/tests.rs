use super::*;
use serde_json::json;

#[test]
fn vault_file_roundtrip_and_delete() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = SourceSecretStore::with_dir(temp.path().join("creds"), false);
    let source_id = Uuid::new_v4();

    assert!(store.get(source_id, "token_secret").unwrap().is_none());

    let backend = store
        .set(source_id, "token_secret", "super-secret-value")
        .unwrap();
    assert_eq!(backend, SecretBackend::VaultFile);

    let vault_path = store.source_vault_path(source_id);
    assert!(vault_path.is_file());
    let raw = std::fs::read(&vault_path).unwrap();
    assert!(
        !raw.windows(b"super-secret-value".len())
            .any(|w| w == b"super-secret-value")
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file_mode = std::fs::metadata(&vault_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(file_mode, 0o600);
        let dir_mode = std::fs::metadata(store.sources_dir())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
    }

    store.set(source_id, "password", "pw-2").unwrap();
    assert_eq!(
        store
            .get(source_id, "token_secret")
            .unwrap()
            .unwrap()
            .as_str(),
        "super-secret-value"
    );
    assert_eq!(
        store.get(source_id, "password").unwrap().unwrap().as_str(),
        "pw-2"
    );

    store.delete_source(source_id).unwrap();
    assert!(!vault_path.exists());
    assert!(store.get(source_id, "token_secret").unwrap().is_none());
}

#[test]
fn resolve_sentinels_aliases_env_and_legacy_plaintext() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = SourceSecretStore::with_dir(temp.path().join("creds"), false);
    let source_id = Uuid::new_v4();

    store.set(source_id, "api_token", "stored-tok").unwrap();

    let cfg = json!({
        "api_token": "secret:api_token",
        "password": "keyring:api_token",
        "token_secret": "vault:api_token",
        "legacy": "plain-legacy-val",
        "empty": ""
    });

    assert_eq!(
        store
            .resolve_config_secret(source_id, &cfg, "api_token")
            .unwrap()
            .unwrap()
            .as_str(),
        "stored-tok"
    );
    assert_eq!(
        store
            .resolve_config_secret(source_id, &cfg, "password")
            .unwrap()
            .unwrap()
            .as_str(),
        "stored-tok"
    );
    assert_eq!(
        store
            .resolve_config_secret(source_id, &cfg, "token_secret")
            .unwrap()
            .unwrap()
            .as_str(),
        "stored-tok"
    );
    assert_eq!(
        store
            .resolve_config_secret(source_id, &cfg, "legacy")
            .unwrap()
            .unwrap()
            .as_str(),
        "plain-legacy-val"
    );
    assert!(
        store
            .resolve_config_secret(source_id, &cfg, "empty")
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .resolve_config_secret(source_id, &cfg, "missing")
            .unwrap()
            .is_none()
    );

    let missing_env = json!({ "api_token": "env:BSSH_TEST_DEFINITELY_UNSET_SECRET_987654" });
    assert!(
        store
            .resolve_config_secret(source_id, &missing_env, "api_token")
            .is_err()
    );

    // PATH is guaranteed to be set on all Unix/Windows test hosts.
    let env_cfg = json!({ "api_token": "env:PATH" });
    assert!(
        store
            .resolve_config_secret(source_id, &env_cfg, "api_token")
            .unwrap()
            .is_some()
    );
}

#[test]
fn migrate_plaintext_secrets_redacts_and_is_idempotent() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = SourceSecretStore::with_dir(temp.path().join("creds"), false);
    let source_id = Uuid::new_v4();

    let original = json!({
        "endpoint": "https://pve.local:8006",
        "token_secret": "pve-secret-123",
        "password": "env:MY_PVE_PASSWORD",
        "api_token": "secret:api_token"
    });

    let migrated = store
        .migrate_plaintext_secrets(source_id, &original)
        .unwrap()
        .expect("should migrate token_secret");
    assert_eq!(migrated["token_secret"], "secret:token_secret");
    assert_eq!(migrated["password"], "env:MY_PVE_PASSWORD");
    assert_eq!(migrated["api_token"], "secret:api_token");
    assert_eq!(migrated["endpoint"], "https://pve.local:8006");

    assert_eq!(
        store
            .resolve_config_secret(source_id, &migrated, "token_secret")
            .unwrap()
            .unwrap()
            .as_str(),
        "pve-secret-123"
    );

    // Second run must be a no-op.
    assert!(
        store
            .migrate_plaintext_secrets(source_id, &migrated)
            .unwrap()
            .is_none()
    );
}

#[test]
fn debug_does_not_leak_secrets() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = SourceSecretStore::with_dir(temp.path().join("creds"), false);
    let source_id = Uuid::new_v4();
    store.set(source_id, "api_token", "ultra-secret").unwrap();
    let dbg = format!("{store:?}");
    assert!(!dbg.contains("ultra-secret"));
}

#[test]
fn invalid_field_names_rejected() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = SourceSecretStore::with_dir(temp.path().join("creds"), false);
    let source_id = Uuid::new_v4();
    assert!(store.set(source_id, "", "val").is_err());
    assert!(store.set(source_id, "a/b", "val").is_err());
}
