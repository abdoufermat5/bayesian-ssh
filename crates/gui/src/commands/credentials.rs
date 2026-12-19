//! Desktop credential-vault commands.
//!
//! Passwords and the vault passphrase travel only over Tauri IPC. They are
//! never placed in argv, process environment (except the askpass helper's
//! vault passphrase), SQLite, exports, or team sync.

use super::{CommandError, open_db_and_config, run_blocking};
use bayesian_ssh::services::credentials::{
    CREDENTIAL_PASSPHRASE_ENV, CredentialStore, VAULT_LOCKED_ERROR,
};
use serde::Serialize;
use zeroize::Zeroizing;

/// Vault lock state for the active environment. Never includes secrets.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct VaultStatus {
    pub locked: bool,
    pub unlocked: bool,
    pub has_credentials: bool,
    pub env_passphrase: bool,
}

/// One host and whether a credential file exists. Passwords are never returned.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct StoredCredentialInfo {
    pub connection_id: String,
    pub name: String,
    pub host: String,
    pub user: String,
    pub has_bastion: bool,
    pub stored: bool,
}

fn store_for_active_env() -> Result<CredentialStore, CommandError> {
    let (_db, config) = open_db_and_config()?;
    Ok(CredentialStore::new(&config))
}

fn vault_status_blocking() -> Result<VaultStatus, CommandError> {
    let store = store_for_active_env()?;
    let unlocked = store.is_unlocked();
    Ok(VaultStatus {
        locked: !unlocked,
        unlocked,
        has_credentials: store.has_any_credentials()?,
        env_passphrase: std::env::var_os(CREDENTIAL_PASSPHRASE_ENV).is_some_and(|v| !v.is_empty()),
    })
}

#[tauri::command]
pub async fn credentials_vault_status() -> Result<VaultStatus, CommandError> {
    run_blocking(vault_status_blocking).await
}

#[tauri::command]
pub async fn credentials_unlock(passphrase: String) -> Result<VaultStatus, CommandError> {
    run_blocking(move || {
        let passphrase = Zeroizing::new(passphrase);
        if passphrase.is_empty() {
            return Err("Enter the credential vault passphrase.".into());
        }
        let store = store_for_active_env()?;
        store
            .unlock(passphrase.as_str())
            .map_err(|e| CommandError::from(e.to_string()))?;
        vault_status_blocking()
    })
    .await
}

#[tauri::command]
pub async fn credentials_lock() -> Result<VaultStatus, CommandError> {
    run_blocking(|| {
        let store = store_for_active_env()?;
        store.lock();
        vault_status_blocking()
    })
    .await
}

#[tauri::command]
pub async fn credentials_list() -> Result<Vec<StoredCredentialInfo>, CommandError> {
    run_blocking(|| {
        let (db, config) = open_db_and_config()?;
        let store = CredentialStore::new(&config);
        let mut listed = Vec::new();
        for connection in db.list_connections(None, false)? {
            listed.push(StoredCredentialInfo {
                connection_id: connection.id.to_string(),
                name: connection.name,
                host: connection.host,
                user: connection.user,
                has_bastion: connection.bastion.is_some(),
                stored: store.has_credential(connection.id),
            });
        }
        Ok(listed)
    })
    .await
}

fn resolve_connection(
    db: &bayesian_ssh::database::Database,
    connection_id: &str,
) -> Result<bayesian_ssh::models::Connection, CommandError> {
    db.connection(connection_id)?
        .ok_or_else(|| CommandError::from(format!("Connection '{connection_id}' not found")))
}

#[tauri::command]
pub async fn credentials_set(
    connection_id: String,
    password: String,
    bastion: bool,
) -> Result<(), CommandError> {
    run_blocking(move || {
        let password = Zeroizing::new(password);
        if password.is_empty() {
            return Err("Password cannot be empty.".into());
        }
        let (db, config) = open_db_and_config()?;
        let connection = resolve_connection(&db, &connection_id)?;
        if bastion && connection.bastion.is_none() {
            return Err("This host has no bastion configured.".into());
        }
        let store = CredentialStore::new(&config);
        if store.vault_is_locked() && store.has_any_credentials()? {
            return Err(format!(
                "{VAULT_LOCKED_ERROR}. Unlock the vault in Settings → Connection, or run `bssh credentials unlock`."
            )
            .into());
        }
        if store.vault_is_locked() {
            return Err(
                "Unlock or create the credential vault in Settings → Connection before storing a password."
                    .into(),
            );
        }
        if bastion {
            store.set_bastion_password(&connection, password)?;
        } else {
            store.set_password(&connection, password)?;
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn credentials_forget(connection_id: String) -> Result<bool, CommandError> {
    run_blocking(move || {
        let (db, config) = open_db_and_config()?;
        let connection = resolve_connection(&db, &connection_id)?;
        let store = CredentialStore::new(&config);
        store
            .remove(connection.id)
            .map_err(|e| CommandError::from(e.to_string()))
    })
    .await
}
