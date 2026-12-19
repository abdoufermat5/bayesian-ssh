//! Stored SSH passwords, bound to the route of a saved connection.
//!
//! Passwords are never stored on [`Connection`] and therefore never leave
//! through export, backup, team sync, `list` or `show`. Each saved password
//! lives in its own encrypted file under the active environment's
//! `credentials/` directory (mode 0700, files 0600), using the existing
//! Argon2id + AES-256-GCM helpers in [`crate::services::crypto`].
//!
//! A record is bound to the connection's route (host, port, user, bastion and
//! Kerberos flag). If a local edit or a team sync changes that route, a
//! lookup no longer matches and the old password is never sent to the new
//! target. Removing a connection removes its credential file.

use std::io::IsTerminal;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use tracing::warn;
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

use crate::config::{AppConfig, enforce_secure_file, ensure_secure_dir};
use crate::models::{Connection, RouteValues};
use crate::services::crypto;

/// Environment variable that supplies the credential-vault passphrase
/// (non-interactive use, scripts, GUI processes started with an unlocked vault).
pub const CREDENTIAL_PASSPHRASE_ENV: &str = "BSSH_CREDENTIAL_PASSPHRASE";
/// Environment variable carrying non-secret askpass routing context (JSON).
pub const ASKPASS_CONTEXT_ENV: &str = "BSSH_ASKPASS_CONTEXT";
/// Name of the generated `SSH_ASKPASS` wrapper in the data directory.
pub(crate) const ASKPASS_WRAPPER_NAME: &str = "askpass.sh";

const CREDENTIAL_VERSION: u8 = 1;

/// Raw encrypted record on disk. Strings are zeroized when dropped.
#[derive(Clone, Serialize, Deserialize)]
struct StoredCredential {
    version: u8,
    route: RouteValues,
    password: Option<String>,
    bastion_password: Option<String>,
}

impl Drop for StoredCredential {
    fn drop(&mut self) {
        if let Some(mut p) = self.password.take() {
            p.zeroize();
        }
        if let Some(mut p) = self.bastion_password.take() {
            p.zeroize();
        }
    }
}

impl StoredCredential {
    fn into_record(mut self) -> CredentialRecord {
        CredentialRecord {
            route: self.route.clone(),
            password: self
                .password
                .take()
                .filter(|p| !p.is_empty())
                .map(Zeroizing::new),
            bastion_password: self
                .bastion_password
                .take()
                .filter(|p| !p.is_empty())
                .map(Zeroizing::new),
        }
    }
}

/// Decrypted, route-checked credential for a connection.
pub struct CredentialRecord {
    pub route: RouteValues,
    pub password: Option<Zeroizing<String>>,
    pub bastion_password: Option<Zeroizing<String>>,
}

impl CredentialRecord {
    pub fn has_any(&self) -> bool {
        self.password.is_some() || self.bastion_password.is_some()
    }
}

/// Non-secret context passed to the hidden `__askpass` helper.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AskpassContext {
    pub environment: String,
    pub connection_id: Uuid,
    pub route: RouteValues,
}

/// Encrypted per-connection credential files for the active environment.
pub struct CredentialStore {
    dir: PathBuf,
}

impl CredentialStore {
    pub fn new(config: &AppConfig) -> Self {
        let dir = config
            .config_file()
            .parent()
            .map(|p| p.join("credentials"))
            .unwrap_or_else(|| PathBuf::from("credentials"));
        Self { dir }
    }

    fn path_for(&self, id: Uuid) -> PathBuf {
        self.dir.join(format!("{id}.enc"))
    }

    /// Whether a credential file exists for this connection id.
    pub fn has_credential(&self, id: Uuid) -> bool {
        self.path_for(id).is_file()
    }

    /// Whether this environment has at least one stored credential file.
    pub fn has_any_credentials(&self) -> Result<bool> {
        Ok(self.any_credential_file()?.is_some())
    }

    /// Delete the stored credential for a connection (no unlock needed).
    pub fn remove(&self, id: Uuid) -> Result<bool> {
        let path = self.path_for(id);
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e).with_context(|| format!("delete credential '{}'", path.display())),
        }
    }

    /// Store or replace the target host password for `connection`.
    pub fn set_password(&self, connection: &Connection, password: Zeroizing<String>) -> Result<()> {
        self.set_field(connection, password, false)
    }

    /// Store or replace the bastion password for `connection`.
    pub fn set_bastion_password(
        &self,
        connection: &Connection,
        password: Zeroizing<String>,
    ) -> Result<()> {
        self.set_field(connection, password, true)
    }

    fn set_field(
        &self,
        connection: &Connection,
        password: Zeroizing<String>,
        bastion: bool,
    ) -> Result<()> {
        let path = self.path_for(connection.id);
        let exists = path.exists();
        let passphrase = self.passphrase_for_save(exists)?;
        let route = RouteValues::of(connection);

        let mut entry = if exists {
            let mut entry = self.decrypt_file(&path, &passphrase)?;
            if entry.route != route {
                if let Some(mut old) = entry.password.take() {
                    old.zeroize();
                }
                if let Some(mut old) = entry.bastion_password.take() {
                    old.zeroize();
                }
                entry.route = route;
            }
            entry
        } else {
            StoredCredential {
                version: CREDENTIAL_VERSION,
                route,
                password: None,
                bastion_password: None,
            }
        };

        if bastion {
            if let Some(mut old) = entry.bastion_password.take() {
                old.zeroize();
            }
            entry.bastion_password = Some(password.as_str().to_owned());
        } else {
            if let Some(mut old) = entry.password.take() {
                old.zeroize();
            }
            entry.password = Some(password.as_str().to_owned());
        }

        let mut plaintext = Zeroizing::new(serde_json::to_vec(&entry)?);
        let encrypted = crypto::encrypt_data(plaintext.as_slice(), passphrase.as_str())
            .context("encrypt stored credential")?;
        plaintext.zeroize();
        // Drop `entry` explicitly so its temporary secret copies are zeroized.
        drop(entry);
        self.write_secret_file(&path, &encrypted)
    }

    /// Look up the stored target password for a connection, checking its route.
    ///
    /// `allow_prompt` permits prompting for the vault passphrase when stdin is
    /// a terminal. Without it (or without `BSSH_CREDENTIAL_PASSPHRASE` / a
    /// previously unlocked cache), a locked vault is an error.
    pub fn password_for(
        &self,
        connection: &Connection,
        allow_prompt: bool,
    ) -> Result<Option<Zeroizing<String>>> {
        let route = RouteValues::of(connection);
        Ok(self
            .load_for_route(connection.id, &route, allow_prompt)?
            .and_then(|record| record.password))
    }

    /// Look up the stored bastion password for a connection, checking its route.
    pub fn bastion_password_for(
        &self,
        connection: &Connection,
        allow_prompt: bool,
    ) -> Result<Option<Zeroizing<String>>> {
        let route = RouteValues::of(connection);
        Ok(self
            .load_for_route(connection.id, &route, allow_prompt)?
            .and_then(|record| record.bastion_password))
    }

    fn load_for_route(
        &self,
        id: Uuid,
        expected_route: &RouteValues,
        allow_prompt: bool,
    ) -> Result<Option<CredentialRecord>> {
        let path = self.path_for(id);
        if !path.is_file() {
            return Ok(None);
        }
        let Some(passphrase) = self.passphrase(allow_prompt)? else {
            bail!("{}", vault::VAULT_LOCKED_ERROR);
        };
        let entry = self.decrypt_file(&path, &passphrase)?;
        if &entry.route != expected_route {
            warn!(
                "Stored credential for connection {id} was saved for a different route \
                 and will not be used"
            );
            return Ok(None);
        }
        Ok(Some(entry.into_record()))
    }

    /// Cache `passphrase` for this credentials directory after verifying it.
    ///
    /// # Errors
    ///
    /// Returns an error when `passphrase` is empty or cannot decrypt an
    /// existing credential file.
    pub fn unlock(&self, passphrase: &str) -> Result<()> {
        vault::reject_empty_passphrase(passphrase)?;
        if let Some(path) = self.any_credential_file()? {
            let secret = Zeroizing::new(passphrase.to_owned());
            self.decrypt_file(&path, &secret)?;
        }
        vault::cache_passphrase(&self.dir, passphrase);
        Ok(())
    }

    /// Drop the in-process passphrase cache for this credentials directory.
    pub fn lock(&self) {
        vault::clear_cached_passphrase(&self.dir);
    }

    /// Whether a vault passphrase is available from the environment or cache.
    #[must_use]
    pub fn is_unlocked(&self) -> bool {
        self.known_passphrase().ok().flatten().is_some()
    }

    /// Whether stored credentials cannot currently be decrypted.
    #[must_use]
    pub fn vault_is_locked(&self) -> bool {
        !self.is_unlocked()
    }

    /// The currently known vault passphrase, from env or process cache.
    /// Never prompts.
    pub(super) fn known_passphrase(&self) -> Result<Option<Zeroizing<String>>> {
        if let Some(passphrase) = vault::env_passphrase() {
            return Ok(Some(passphrase));
        }
        Ok(vault::cached_passphrase(&self.dir))
    }

    fn any_credential_file(&self) -> Result<Option<PathBuf>> {
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                return Err(e)
                    .with_context(|| format!("list credentials '{}'", self.dir.display()));
            }
        };
        for entry in entries {
            let path = entry
                .with_context(|| format!("list credentials '{}'", self.dir.display()))?
                .path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("enc") && path.is_file() {
                return Ok(Some(path));
            }
        }
        Ok(None)
    }

    fn passphrase(&self, allow_prompt: bool) -> Result<Option<Zeroizing<String>>> {
        if let Some(passphrase) = self.known_passphrase()? {
            return Ok(Some(passphrase));
        }
        if allow_prompt && std::io::stdin().is_terminal() {
            let passphrase =
                Zeroizing::new(rpassword::prompt_password("Credential vault passphrase: ")?);
            if passphrase.is_empty() {
                bail!("credential vault passphrase cannot be empty");
            }
            vault::cache_passphrase(&self.dir, passphrase.as_str());
            return Ok(Some(passphrase));
        }
        Ok(None)
    }

    fn passphrase_for_save(&self, existing: bool) -> Result<Zeroizing<String>> {
        if let Some(passphrase) = self.known_passphrase()? {
            return Ok(passphrase);
        }
        if !std::io::stdin().is_terminal() {
            bail!(
                "the credential vault needs a passphrase; set {CREDENTIAL_PASSPHRASE_ENV} \
                 in non-interactive use"
            );
        }
        let prompt = if existing {
            "Credential vault passphrase: "
        } else {
            "Choose a passphrase for the credential vault: "
        };
        let first = Zeroizing::new(rpassword::prompt_password(prompt)?);
        if first.is_empty() {
            bail!("credential vault passphrase cannot be empty");
        }
        if !existing {
            let confirm = Zeroizing::new(rpassword::prompt_password(
                "Confirm credential vault passphrase: ",
            )?);
            if first.as_str() != confirm.as_str() {
                bail!("credential vault passphrases did not match");
            }
        }
        vault::cache_passphrase(&self.dir, first.as_str());
        Ok(first)
    }

    fn decrypt_file(
        &self,
        path: &Path,
        passphrase: &Zeroizing<String>,
    ) -> Result<StoredCredential> {
        let encrypted =
            std::fs::read(path).with_context(|| format!("read credential '{}'", path.display()))?;
        let plaintext = Zeroizing::new(
            crypto::decrypt_data(&encrypted, passphrase.as_str()).with_context(|| {
                format!(
                    "decrypt credential '{}' (wrong vault passphrase?)",
                    path.display()
                )
            })?,
        );
        let entry: StoredCredential =
            serde_json::from_slice(&plaintext).context("parse stored credential")?;
        if entry.version != CREDENTIAL_VERSION {
            bail!(
                "unsupported stored credential version {} in '{}'",
                entry.version,
                path.display()
            );
        }
        Ok(entry)
    }

    fn write_secret_file(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        let parent = path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("credential path has no parent directory"))?;
        ensure_secure_dir(parent)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent)
            .with_context(|| format!("create temp credential in '{}'", parent.display()))?;
        tmp.write_all(bytes).context("write temp credential file")?;
        tmp.flush().context("flush temp credential file")?;
        tmp.as_file().sync_all().ok();
        tmp.persist(path)
            .map_err(|e| anyhow::anyhow!("rename temp credential into place: {}", e.error))?;
        enforce_secure_file(path);
        Ok(())
    }
}

mod askpass;
mod discovery;
mod vault;

pub use askpass::{
    add_single_password_prompt, askpass, askpass_env, askpass_wrapper_path, data_dir,
    ensure_askpass_wrapper,
};
pub use discovery::ASKPASS_BIN_ENV;
pub use vault::{
    MISSING_STORED_PASSWORD_ERROR, VAULT_LOCKED_ERROR, is_unlocked, lock, unlock, vault_is_locked,
};

#[cfg(test)]
mod tests {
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
}
