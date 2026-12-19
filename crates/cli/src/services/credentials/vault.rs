//! In-process credential-vault unlock cache and public lock helpers.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use anyhow::{Result, bail};
use zeroize::Zeroizing;

use super::{CREDENTIAL_PASSPHRASE_ENV, CredentialStore};
use crate::config::AppConfig;

/// Frozen error when a stored credential exists but the vault cannot be opened.
pub const VAULT_LOCKED_ERROR: &str = "credential vault is locked; unlock it with `bssh credentials unlock` or set BSSH_CREDENTIAL_PASSPHRASE";

/// Frozen error when askpass needs a target password that was never stored.
pub const MISSING_STORED_PASSWORD_ERROR: &str =
    "no stored password for this connection; set one with `bssh credentials set`";

/// Cache the vault passphrase for the active environment's credentials dir.
///
/// GUI and MCP processes stay unlocked for later lookups. The SSH password
/// itself is never accepted here. Scripts can still set
/// [`CREDENTIAL_PASSPHRASE_ENV`] instead of calling this.
///
/// # Errors
///
/// Returns an error when `passphrase` is empty or does not decrypt an
/// existing credential file.
pub fn unlock(config: &AppConfig, passphrase: &str) -> Result<()> {
    CredentialStore::new(config).unlock(passphrase)
}

/// Drop the in-process vault passphrase for the active credentials dir.
///
/// [`CREDENTIAL_PASSPHRASE_ENV`] still unlocks the vault while it is set.
pub fn lock(config: &AppConfig) {
    CredentialStore::new(config).lock();
}

/// Whether a vault passphrase is available from the environment or cache.
#[must_use]
pub fn is_unlocked(config: &AppConfig) -> bool {
    CredentialStore::new(config).is_unlocked()
}

/// Whether stored credentials cannot currently be decrypted.
#[must_use]
pub fn vault_is_locked(config: &AppConfig) -> bool {
    CredentialStore::new(config).vault_is_locked()
}

pub(super) fn env_passphrase() -> Option<Zeroizing<String>> {
    std::env::var(CREDENTIAL_PASSPHRASE_ENV)
        .ok()
        .filter(|p| !p.is_empty())
        .map(Zeroizing::new)
}

fn passphrase_cache() -> &'static Mutex<HashMap<PathBuf, Zeroizing<String>>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Zeroizing<String>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn cached_passphrase(dir: &Path) -> Option<Zeroizing<String>> {
    let cache = passphrase_cache()
        .lock()
        .expect("credential passphrase cache lock poisoned");
    cache
        .get(dir)
        .map(|p| Zeroizing::new(p.as_str().to_owned()))
}

pub(super) fn cache_passphrase(dir: &Path, passphrase: &str) {
    let mut cache = passphrase_cache()
        .lock()
        .expect("credential passphrase cache lock poisoned");
    cache.insert(dir.to_path_buf(), Zeroizing::new(passphrase.to_owned()));
}

pub(super) fn clear_cached_passphrase(dir: &Path) {
    let mut cache = passphrase_cache()
        .lock()
        .expect("credential passphrase cache lock poisoned");
    cache.remove(dir);
}

pub(super) fn empty_passphrase_error() -> anyhow::Error {
    anyhow::anyhow!("credential vault passphrase cannot be empty")
}

pub(super) fn reject_empty_passphrase(passphrase: &str) -> Result<()> {
    if passphrase.is_empty() {
        bail!("{}", empty_passphrase_error());
    }
    Ok(())
}
