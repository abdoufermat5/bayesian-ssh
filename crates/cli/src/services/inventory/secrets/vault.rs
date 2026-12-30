use super::{
    MACHINE_KEY_LEN, SOURCE_KEY_FILE, SOURCES_SUBDIR, SourceSecretStore, StoredSourceSecrets,
    VAULT_RECORD_VERSION,
};
use crate::config::{enforce_secure_file, ensure_secure_dir};
use crate::services::credentials::{CREDENTIAL_PASSPHRASE_ENV, SECRET_CACHE_TTL, SecretFileCache};
use crate::services::crypto;

static SOURCE_SECRET_CACHE: SecretFileCache = SecretFileCache::new(SECRET_CACHE_TTL, 64);
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use rand::RngCore;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

impl SourceSecretStore {
    pub(super) fn sources_dir(&self) -> PathBuf {
        self.base_dir.join(SOURCES_SUBDIR)
    }

    pub(super) fn source_vault_path(&self, source_id: Uuid) -> PathBuf {
        self.sources_dir().join(format!("{source_id}.enc"))
    }

    pub(super) fn machine_key_path(&self) -> PathBuf {
        self.base_dir.join(SOURCE_KEY_FILE)
    }

    fn vault_passphrase_for_write(&self) -> Result<Zeroizing<String>> {
        if let Some(pass) = env_passphrase() {
            return Ok(pass);
        }
        let key_path = self.machine_key_path();
        if key_path.is_file() {
            return read_machine_key(&key_path);
        }
        ensure_secure_dir(&self.base_dir)?;
        let mut raw_key = Zeroizing::new([0u8; MACHINE_KEY_LEN]);
        rand::rngs::OsRng.fill_bytes(&mut *raw_key);
        let encoded = Zeroizing::new(BASE64_STANDARD.encode(*raw_key));
        write_secure_file(&key_path, encoded.as_bytes())?;
        Ok(encoded)
    }

    fn vault_passphrase_for_read(&self) -> Result<Option<Zeroizing<String>>> {
        if let Some(pass) = env_passphrase() {
            return Ok(Some(pass));
        }
        let key_path = self.machine_key_path();
        if key_path.is_file() {
            return Ok(Some(read_machine_key(&key_path)?));
        }
        Ok(None)
    }

    pub(super) fn invalidate_vault_cache(&self, source_id: Uuid) {
        SOURCE_SECRET_CACHE.invalidate_path(&self.source_vault_path(source_id));
    }

    fn load_vault_record(&self, source_id: Uuid) -> Result<Option<StoredSourceSecrets>> {
        let path = self.source_vault_path(source_id);
        if !path.is_file() {
            return Ok(None);
        }
        let Some(passphrase) = self.vault_passphrase_for_read()? else {
            bail!(
                "source secret vault file '{}' exists, but neither {CREDENTIAL_PASSPHRASE_ENV} nor '{}' is available",
                path.display(),
                self.machine_key_path().display()
            );
        };
        let plaintext = SOURCE_SECRET_CACHE.load_or_decrypt(&path, passphrase.as_str(), || {
            format!(
                "decrypt source secret vault '{}' (wrong passphrase or key?)",
                path.display()
            )
        })?;
        let record: StoredSourceSecrets =
            serde_json::from_slice(&plaintext).context("parse source secret vault record")?;
        if record.version != VAULT_RECORD_VERSION {
            bail!(
                "unsupported source secret vault version {} in '{}'",
                record.version,
                path.display()
            );
        }
        Ok(Some(record))
    }

    fn save_vault_record(&self, source_id: Uuid, record: &StoredSourceSecrets) -> Result<()> {
        let passphrase = self.vault_passphrase_for_write()?;
        let mut plaintext =
            Zeroizing::new(serde_json::to_vec(record).context("serialize source secret record")?);
        let encrypted = crypto::encrypt_data(&plaintext, passphrase.as_str())
            .context("encrypt source secret record")?;
        plaintext.zeroize();

        let dir = self.sources_dir();
        ensure_secure_dir(&dir)?;
        let path = self.source_vault_path(source_id);
        write_secure_file(&path, &encrypted)?;
        SOURCE_SECRET_CACHE.invalidate_path(&path);
        Ok(())
    }

    pub(super) fn set_vault_field(&self, source_id: Uuid, field: &str, value: &str) -> Result<()> {
        let mut record =
            self.load_vault_record(source_id)?
                .unwrap_or_else(|| StoredSourceSecrets {
                    version: VAULT_RECORD_VERSION,
                    secrets: BTreeMap::new(),
                });
        if let Some(mut old) = record.secrets.insert(field.to_owned(), value.to_owned()) {
            old.zeroize();
        }
        let result = self.save_vault_record(source_id, &record);
        drop(record);
        result
    }

    pub(super) fn get_vault_field(
        &self,
        source_id: Uuid,
        field: &str,
    ) -> Result<Option<Zeroizing<String>>> {
        let Some(mut record) = self.load_vault_record(source_id)? else {
            return Ok(None);
        };
        Ok(record
            .secrets
            .remove(field)
            .filter(|s| !s.is_empty())
            .map(Zeroizing::new))
    }

    pub(super) fn remove_vault_field(&self, source_id: Uuid, field: &str) -> Result<()> {
        let path = self.source_vault_path(source_id);
        if !path.is_file() {
            return Ok(());
        }
        let Some(mut record) = self.load_vault_record(source_id)? else {
            return Ok(());
        };
        if let Some(mut removed) = record.secrets.remove(field) {
            removed.zeroize();
            if record.secrets.is_empty() {
                let _ = std::fs::remove_file(&path);
                SOURCE_SECRET_CACHE.invalidate_path(&path);
            } else {
                self.save_vault_record(source_id, &record)?;
            }
        }
        Ok(())
    }
}

fn env_passphrase() -> Option<Zeroizing<String>> {
    std::env::var(CREDENTIAL_PASSPHRASE_ENV)
        .ok()
        .filter(|p| !p.is_empty())
        .map(Zeroizing::new)
}

fn read_machine_key(path: &Path) -> Result<Zeroizing<String>> {
    enforce_secure_file(path);
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("read source vault key '{}'", path.display()))?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("source vault key file '{}' is empty", path.display());
    }
    Ok(Zeroizing::new(trimmed.to_owned()))
}

fn write_secure_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or_else(|| {
        anyhow!(
            "secret file path '{}' has no parent directory",
            path.display()
        )
    })?;
    ensure_secure_dir(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)
        .with_context(|| format!("create temp secret file in '{}'", parent.display()))?;
    tmp.write_all(bytes).context("write temp secret file")?;
    tmp.flush().context("flush temp secret file")?;
    let _ = tmp.as_file().sync_all();
    tmp.persist(path)
        .map_err(|e| anyhow!("rename temp secret file into place: {}", e.error))?;
    enforce_secure_file(path);
    Ok(())
}
