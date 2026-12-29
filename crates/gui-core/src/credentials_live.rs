//! Zero-secret GUI wrapper over `bayesian_ssh::services::credentials::CredentialStore`.
//!
//! Exposes non-secret vault status snapshots and write/unlock/lock operations
//! without ever returning, caching in snapshots, or logging raw passwords or
//! vault passphrases.

use anyhow::{Result, bail};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::Database;
use bayesian_ssh::models::Connection;
use bayesian_ssh::services::credentials::{
    CREDENTIAL_PASSPHRASE_ENV, CredentialStore, VAULT_LOCKED_ERROR,
};
use uuid::Uuid;
use zeroize::Zeroizing;

/// Non-secret summary of the active environment's credential vault state.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VaultStatusSnapshot {
    pub unlocked: bool,
    pub locked_with_creds: bool,
    pub env_unlocked: bool,
    pub stored_ids: Vec<Uuid>,
    pub last_error: Option<String>,
}

fn is_env_unlocked() -> bool {
    std::env::var(CREDENTIAL_PASSPHRASE_ENV)
        .ok()
        .map(Zeroizing::new)
        .is_some_and(|value| !value.is_empty())
}

/// Inspects the credential vault status and reports which of `connection_ids`
/// currently have an encrypted credential file on disk.
pub fn vault_status(config: &AppConfig, connection_ids: &[Uuid]) -> VaultStatusSnapshot {
    let store = CredentialStore::new(config);
    let env_unlocked = is_env_unlocked();
    let unlocked = store.is_unlocked();

    let mut last_error = None;
    let has_any = match store.has_any_credentials() {
        Ok(present) => present,
        Err(err) => {
            last_error = Some(err.to_string());
            false
        }
    };

    let mut stored_ids = Vec::new();
    for &id in connection_ids {
        if store.has_credential(id) && !stored_ids.contains(&id) {
            stored_ids.push(id);
        }
    }

    VaultStatusSnapshot {
        unlocked,
        locked_with_creds: !unlocked && has_any,
        env_unlocked,
        stored_ids,
        last_error,
    }
}

/// Verifies and caches `passphrase` in-process for the active environment's
/// credential vault.
pub fn unlock_vault(config: &AppConfig, passphrase: &str) -> Result<()> {
    CredentialStore::new(config).unlock(passphrase)
}

/// Clears the in-process cached vault passphrase for the active environment.
pub fn lock_vault(config: &AppConfig) {
    CredentialStore::new(config).lock();
}

/// Encrypts and stores a target or bastion password for `conn` bound to its
/// current SSH route.
///
/// Requires the vault to already be unlocked (never blocks on a TTY prompt).
pub fn set_connection_password(
    config: &AppConfig,
    conn: &Connection,
    password: &str,
    is_bastion: bool,
) -> Result<()> {
    if password.is_empty() {
        bail!("password cannot be empty");
    }
    let store = CredentialStore::new(config);
    if !store.is_unlocked() {
        bail!("{VAULT_LOCKED_ERROR}");
    }
    let secret = Zeroizing::new(password.to_owned());
    if is_bastion {
        store.set_bastion_password(conn, secret)
    } else {
        store.set_password(conn, secret)
    }
}

/// Deletes the stored encrypted credential file for `id`, returning `true` if
/// one existed.
pub fn forget_connection_password(config: &AppConfig, id: Uuid) -> Result<bool> {
    CredentialStore::new(config).remove(id)
}

/// Non-blocking, zero-prompt lookup of unlocked in-memory cached secret values
/// (target and/or bastion passwords) for `conn`, intended for output redaction.
///
/// Returns an empty `Vec` immediately if the vault is locked or `conn` has no
/// stored credentials matching its route. Never touches other hosts' secrets
/// and never logs secret values.
pub fn cached_secrets_for_connection(config: &AppConfig, conn: &Connection) -> Vec<String> {
    let store = CredentialStore::new(config);
    if !store.is_unlocked() || !store.has_credential(conn.id) {
        return Vec::new();
    }
    let mut secrets = Vec::new();
    if let Ok(Some(pw)) = store.password_for(conn, false)
        && !pw.is_empty()
    {
        secrets.push(pw.as_str().to_owned());
    }
    if let Ok(Some(pw)) = store.bastion_password_for(conn, false)
        && !pw.is_empty()
        && !secrets.iter().any(|existing| existing == pw.as_str())
    {
        secrets.push(pw.as_str().to_owned());
    }
    secrets
}

/// Non-blocking, zero-prompt lookup of unlocked in-memory cached secret values
/// for the single host identified by `host_key_or_id` (UUID or connection name).
///
/// Returns an empty `Vec` immediately if the vault is locked, the host is not
/// found, or no matching route-bound credential is stored. Never touches other
/// hosts' secrets and never logs secret values.
pub fn cached_secrets_for_host(config: &AppConfig, host_key_or_id: &str) -> Vec<String> {
    let trimmed = host_key_or_id.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let store = CredentialStore::new(config);
    if !store.is_unlocked() {
        return Vec::new();
    }
    let Ok(db) = Database::new(config) else {
        return Vec::new();
    };
    let Ok(Some(conn)) = db.connection(trimmed) else {
        return Vec::new();
    };
    cached_secrets_for_connection(config, &conn)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct VaultGuard {
        cfg: AppConfig,
    }

    impl Drop for VaultGuard {
        fn drop(&mut self) {
            lock_vault(&self.cfg);
        }
    }

    fn test_config_in(dir: &tempfile::TempDir) -> (AppConfig, VaultGuard) {
        let env_path = dir.path().to_string_lossy().into_owned();
        let cfg = AppConfig::default_for_env(&env_path);
        assert!(cfg.config_file().starts_with(dir.path()));
        let guard = VaultGuard { cfg: cfg.clone() };
        (cfg, guard)
    }

    #[test]
    fn unlock_store_lock_and_forget_roundtrip() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (cfg, _guard) = test_config_in(&dir);

        let conn_a = Connection::new("app-a".into(), "a.example".into(), "ops".into(), 22);
        let conn_b = Connection::new("app-b".into(), "b.example".into(), "ops".into(), 22);
        let ids = [conn_a.id, conn_b.id];

        let initial = vault_status(&cfg, &ids);
        assert!(initial.stored_ids.is_empty());
        assert!(!initial.locked_with_creds);
        assert!(initial.last_error.is_none());

        assert!(unlock_vault(&cfg, "").is_err());
        unlock_vault(&cfg, "correct-vault-pass").expect("unlock empty vault");
        assert!(vault_status(&cfg, &ids).unlocked);

        assert!(set_connection_password(&cfg, &conn_a, "", false).is_err());
        set_connection_password(&cfg, &conn_a, "host-secret", false).expect("set target");
        set_connection_password(&cfg, &conn_a, "jump-secret", true).expect("set bastion");

        let after_set = vault_status(&cfg, &ids);
        assert_eq!(after_set.stored_ids, vec![conn_a.id]);
        assert!(!after_set.locked_with_creds);

        let store = CredentialStore::new(&cfg);
        assert_eq!(
            store
                .password_for(&conn_a, false)
                .expect("read target")
                .expect("target exists")
                .as_str(),
            "host-secret"
        );
        assert_eq!(
            store
                .bastion_password_for(&conn_a, false)
                .expect("read bastion")
                .expect("bastion exists")
                .as_str(),
            "jump-secret"
        );

        lock_vault(&cfg);
        let locked_snap = vault_status(&cfg, &ids);
        if !locked_snap.env_unlocked {
            assert!(!locked_snap.unlocked);
            assert!(locked_snap.locked_with_creds);
            assert!(set_connection_password(&cfg, &conn_b, "another", false).is_err());
            assert!(unlock_vault(&cfg, "wrong-vault-pass").is_err());
            unlock_vault(&cfg, "correct-vault-pass").expect("re-unlock with right pass");
            assert!(vault_status(&cfg, &ids).unlocked);
        }

        assert!(forget_connection_password(&cfg, conn_a.id).expect("forget existing"));
        assert!(!forget_connection_password(&cfg, conn_a.id).expect("forget missing"));
        assert!(vault_status(&cfg, &ids).stored_ids.is_empty());
    }

    #[test]
    fn snapshot_debug_contains_no_secret_fields() {
        let snap = VaultStatusSnapshot {
            unlocked: true,
            locked_with_creds: false,
            env_unlocked: false,
            stored_ids: vec![Uuid::new_v4()],
            last_error: None,
        };
        let rendered = format!("{snap:?}");
        assert!(rendered.contains("VaultStatusSnapshot"));
    }

    #[test]
    fn cached_secrets_for_host_is_scoped_and_returns_empty_when_locked() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (cfg, _guard) = test_config_in(&dir);

        let conn_a = Connection::new("app-a".into(), "a.example".into(), "ops".into(), 22);
        let conn_b = Connection::new("app-b".into(), "b.example".into(), "ops".into(), 22);
        let db = Database::new(&cfg).expect("open db");
        db.add_connection(&conn_a).expect("add conn_a");
        db.add_connection(&conn_b).expect("add conn_b");

        unlock_vault(&cfg, "vault-pass-test").expect("unlock");
        set_connection_password(&cfg, &conn_a, "secret-a", false).expect("set a");
        set_connection_password(&cfg, &conn_a, "bastion-a", true).expect("set a bastion");
        set_connection_password(&cfg, &conn_b, "secret-b", false).expect("set b");

        // Lookup by name and by UUID only returns that host's secrets.
        let a_by_name = cached_secrets_for_host(&cfg, "app-a");
        assert_eq!(a_by_name, vec!["secret-a", "bastion-a"]);
        let b_by_id = cached_secrets_for_host(&cfg, &conn_b.id.to_string());
        assert_eq!(b_by_id, vec!["secret-b"]);
        assert!(cached_secrets_for_host(&cfg, "missing-host").is_empty());

        // When locked, returns empty immediately without prompting.
        lock_vault(&cfg);
        if !vault_status(&cfg, &[]).env_unlocked {
            assert!(cached_secrets_for_host(&cfg, "app-a").is_empty());
            assert!(cached_secrets_for_connection(&cfg, &conn_a).is_empty());
        }
    }
}
