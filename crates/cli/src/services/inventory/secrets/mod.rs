//! Secure secret storage for inventory sources.
//!
//! Secrets are keyed by `(source_id, field)` (for example `"token_secret"`,
//! `"password"`, or `"api_token"`) and never stored as plaintext in SQLite.
//!
//! Configuration values in `sources.config` follow this sentinel convention:
//! - `"secret:<field>"` (and legacy aliases `"keyring:<field>"` /
//!   `"vault:<field>"`): resolved from [`SourceSecretStore`].
//! - `"env:<VAR_NAME>"`: resolved dynamically from the process environment at
//!   runtime and never written to disk.
//! - Any other non-empty string: treated as a legacy plaintext secret when
//!   reading, and migrated to `"secret:<field>"` by
//!   [`SourceSecretStore::migrate_plaintext_secrets`].
//!
//! Backends are tried in order:
//! 1. **OS keyring** (`secret-tool` on Linux, `security` on macOS) with a 3s
//!    timeout so a missing or locked session daemon never hangs.
//! 2. **Encrypted vault file** under `<base_dir>/sources/<source_id>.enc`
//!    (dir `0700`, file `0600`), using the project's Argon2id + AES-256-GCM
//!    helpers in [`crate::services::crypto`].

pub(crate) mod keyring;
mod migrate;
mod vault;

use self::keyring::{keyring_clear_source, keyring_get, keyring_set};

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use tracing::debug;
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

use crate::config::AppConfig;

/// Canonical config sentinel prefix for secrets stored in [`SourceSecretStore`].
pub const SECRET_SENTINEL_PREFIX: &str = "secret:";
/// Alias config sentinel prefix accepted when reading.
pub const KEYRING_SENTINEL_PREFIX: &str = "keyring:";
/// Alias config sentinel prefix accepted when reading.
pub const VAULT_SENTINEL_PREFIX: &str = "vault:";
/// Config sentinel prefix for secrets resolved dynamically from an environment variable.
pub const ENV_SENTINEL_PREFIX: &str = "env:";

/// Known secret field names scanned by [`SourceSecretStore::migrate_plaintext_secrets`].
pub const KNOWN_SECRET_FIELDS: &[&str] = &["token_secret", "password", "api_token"];

/// Set to `"1"` (or `"true"`) to bypass OS keyring commands and use only the
/// encrypted vault file backend.
pub const DISABLE_KEYRING_ENV: &str = "BSSH_DISABLE_KEYRING";

pub(super) const KEYRING_SERVICE: &str = "bayesian-ssh";
pub(super) const KEYRING_TIMEOUT: Duration = Duration::from_secs(3);
pub(super) const VAULT_RECORD_VERSION: u8 = 1;
pub(super) const SOURCE_KEY_FILE: &str = ".source_key";
pub(super) const SOURCES_SUBDIR: &str = "sources";
pub(super) const MACHINE_KEY_LEN: usize = 32;

/// Backend that persisted a source secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretBackend {
    /// Stored in the operating system keyring (`secret-tool` / `security`).
    Keyring,
    /// Stored in an encrypted per-source vault file on disk.
    VaultFile,
}

/// Encrypted per-source secret map stored on disk.
#[derive(Serialize, Deserialize)]
pub(super) struct StoredSourceSecrets {
    pub(super) version: u8,
    pub(super) secrets: BTreeMap<String, String>,
}

impl Drop for StoredSourceSecrets {
    fn drop(&mut self) {
        for value in self.secrets.values_mut() {
            value.zeroize();
        }
    }
}

/// Manages inventory source secrets across OS keyring and encrypted vault files.
#[derive(Clone)]
pub struct SourceSecretStore {
    base_dir: PathBuf,
    allow_keyring: bool,
}

impl std::fmt::Debug for SourceSecretStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SourceSecretStore")
            .field("base_dir", &self.base_dir)
            .field("allow_keyring", &self.allow_keyring)
            .finish()
    }
}

impl Default for SourceSecretStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SourceSecretStore {
    /// Create a store rooted at `<config_dir>/bayesian-ssh/credentials`.
    #[must_use]
    pub fn new() -> Self {
        let base_dir = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("bayesian-ssh")
            .join("credentials");
        Self {
            base_dir,
            allow_keyring: !keyring_disabled_by_env(),
        }
    }

    /// Create a store rooted at the active environment's `credentials/` directory.
    #[must_use]
    pub fn for_config(config: &AppConfig) -> Self {
        let base_dir = config
            .config_file()
            .parent()
            .map(|p| p.join("credentials"))
            .unwrap_or_else(|| PathBuf::from("credentials"));
        Self {
            base_dir,
            allow_keyring: !keyring_disabled_by_env(),
        }
    }

    /// Create a store rooted at `dir`, explicitly controlling OS keyring usage.
    ///
    /// Intended for isolated tests and custom storage layouts.
    #[must_use]
    pub fn with_dir(dir: PathBuf, allow_keyring: bool) -> Self {
        Self {
            base_dir: dir,
            allow_keyring,
        }
    }

    /// Store `value` for `(source_id, field)` in the best available backend.
    ///
    /// Tries the OS keyring first when enabled; transparently falls back to the
    /// encrypted vault file if the keyring CLI is missing, fails, or times out.
    pub fn set(&self, source_id: Uuid, field: &str, value: &str) -> Result<SecretBackend> {
        let field = validate_field_name(field)?;
        let secret = Zeroizing::new(value.to_owned());

        if self.use_keyring() {
            match keyring_set(source_id, field, secret.as_str()) {
                Ok(()) => {
                    // Best-effort cleanup of any stale vault copy for this field.
                    let _ = self.remove_vault_field(source_id, field);
                    return Ok(SecretBackend::Keyring);
                }
                Err(err) => {
                    debug!(
                        %source_id,
                        field,
                        error = %err,
                        "OS keyring unavailable for source secret; falling back to encrypted vault file"
                    );
                }
            }
        }

        self.set_vault_field(source_id, field, secret.as_str())?;
        Ok(SecretBackend::VaultFile)
    }

    /// Retrieve the stored secret for `(source_id, field)`, if present.
    pub fn get(&self, source_id: Uuid, field: &str) -> Result<Option<Zeroizing<String>>> {
        let field = validate_field_name(field)?;

        // Check the local encrypted vault first when it exists so reads avoid
        // spawning `secret-tool` / `security` (and its 20ms poll loop).
        if self.source_vault_path(source_id).is_file()
            && let Some(secret) = self.get_vault_field(source_id, field)?
        {
            return Ok(Some(secret));
        }

        if self.use_keyring() {
            match keyring_get(source_id, field) {
                Ok(Some(secret)) if !secret.is_empty() => return Ok(Some(secret)),
                Ok(_) => {}
                Err(err) => {
                    debug!(
                        %source_id,
                        field,
                        error = %err,
                        "OS keyring lookup failed for source secret; checking encrypted vault file"
                    );
                }
            }
        }

        Ok(None)
    }

    /// Delete all secrets associated with `source_id` from both backends.
    pub fn delete_source(&self, source_id: Uuid) -> Result<()> {
        if self.use_keyring()
            && let Err(err) = keyring_clear_source(source_id)
        {
            debug!(
                %source_id,
                error = %err,
                "best-effort OS keyring clear failed while deleting source secrets"
            );
        }

        let path = self.source_vault_path(source_id);
        self.invalidate_vault_cache(source_id);
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => {
                Err(err).with_context(|| format!("delete source secret file '{}'", path.display()))
            }
        }
    }

    fn use_keyring(&self) -> bool {
        self.allow_keyring && !keyring_disabled_by_env()
    }
}

/// Returns `true` if `value` is a secret sentinel (`secret:`, `keyring:`,
/// `vault:`, or `env:`).
#[must_use]
pub fn is_secret_sentinel(value: &str) -> bool {
    value.starts_with(ENV_SENTINEL_PREFIX) || strip_store_sentinel(value).is_some()
}

pub(super) fn strip_store_sentinel(value: &str) -> Option<&str> {
    value
        .strip_prefix(SECRET_SENTINEL_PREFIX)
        .or_else(|| value.strip_prefix(KEYRING_SENTINEL_PREFIX))
        .or_else(|| value.strip_prefix(VAULT_SENTINEL_PREFIX))
}

pub(super) fn validate_field_name(field: &str) -> Result<&str> {
    let field = field.trim();
    if field.is_empty() || field.contains('\0') || field.contains('/') {
        bail!("invalid source secret field name '{field}'");
    }
    Ok(field)
}

fn keyring_disabled_by_env() -> bool {
    std::env::var(DISABLE_KEYRING_ENV)
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

#[cfg(test)]
mod tests;
