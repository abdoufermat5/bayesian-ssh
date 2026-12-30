//! Encrypted vault-file fallback for BYOK LLM API keys (`0700` dir, `0600` files).

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use rand::RngCore;
use zeroize::{Zeroize, Zeroizing};

use super::{
    LLM_KEY_FILE, LLM_SUBDIR, LlmSecretStore, MACHINE_KEY_LEN, StoredLlmSecrets,
    VAULT_RECORD_VERSION,
};
use crate::config::{enforce_secure_file, ensure_secure_dir};
use crate::services::credentials::{CREDENTIAL_PASSPHRASE_ENV, SECRET_CACHE_TTL, SecretFileCache};
use crate::services::crypto;

static LLM_SECRET_CACHE: SecretFileCache = SecretFileCache::new(SECRET_CACHE_TTL, 16);

impl LlmSecretStore {
    fn vault_path(&self) -> PathBuf {
        self.base_dir.join(LLM_SUBDIR).join("providers.enc")
    }

    fn machine_key_path(&self) -> PathBuf {
        self.base_dir.join(LLM_KEY_FILE)
    }

    fn passphrase_for_write(&self) -> Result<Zeroizing<String>> {
        if let Some(pass) = env_passphrase() {
            return Ok(pass);
        }
        let key_path = self.machine_key_path();
        if key_path.is_file() {
            return read_machine_key(&key_path);
        }
        ensure_secure_dir(&self.base_dir)?;
        let mut raw = Zeroizing::new([0u8; MACHINE_KEY_LEN]);
        rand::rngs::OsRng.fill_bytes(&mut *raw);
        let encoded = Zeroizing::new(BASE64_STANDARD.encode(*raw));
        write_secure_file(&key_path, encoded.as_bytes())?;
        Ok(encoded)
    }

    fn passphrase_for_read(&self) -> Result<Option<Zeroizing<String>>> {
        if let Some(pass) = env_passphrase() {
            return Ok(Some(pass));
        }
        let key_path = self.machine_key_path();
        if key_path.is_file() {
            return Ok(Some(read_machine_key(&key_path)?));
        }
        Ok(None)
    }

    fn load_record(&self) -> Result<Option<StoredLlmSecrets>> {
        let path = self.vault_path();
        if !path.is_file() {
            return Ok(None);
        }
        let Some(pass) = self.passphrase_for_read()? else {
            bail!(
                "LLM vault file '{}' exists, but neither {CREDENTIAL_PASSPHRASE_ENV} nor '{}' is available",
                path.display(),
                self.machine_key_path().display()
            );
        };
        let plain = LLM_SECRET_CACHE.load_or_decrypt(&path, pass.as_str(), || {
            format!("decrypt LLM vault '{}'", path.display())
        })?;
        let record: StoredLlmSecrets =
            serde_json::from_slice(&plain).context("parse LLM vault record")?;
        if record.version != VAULT_RECORD_VERSION {
            bail!("unsupported LLM vault version {}", record.version);
        }
        Ok(Some(record))
    }

    fn save_record(&self, record: &StoredLlmSecrets) -> Result<()> {
        let pass = self.passphrase_for_write()?;
        let mut plain =
            Zeroizing::new(serde_json::to_vec(record).context("serialize LLM vault record")?);
        let encrypted =
            crypto::encrypt_data(&plain, pass.as_str()).context("encrypt LLM vault record")?;
        plain.zeroize();
        let dir = self.base_dir.join(LLM_SUBDIR);
        ensure_secure_dir(&dir)?;
        let path = self.vault_path();
        write_secure_file(&path, &encrypted)?;
        LLM_SECRET_CACHE.invalidate_path(&path);
        Ok(())
    }

    pub(super) fn set_vault(&self, id: &str, value: &str) -> Result<()> {
        let mut record = self.load_record()?.unwrap_or_else(|| StoredLlmSecrets {
            version: VAULT_RECORD_VERSION,
            secrets: BTreeMap::new(),
        });
        if let Some(mut old) = record.secrets.insert(id.to_owned(), value.to_owned()) {
            old.zeroize();
        }
        let res = self.save_record(&record);
        drop(record);
        res
    }

    pub(super) fn get_vault(&self, id: &str) -> Result<Option<Zeroizing<String>>> {
        let Some(mut record) = self.load_record()? else {
            return Ok(None);
        };
        Ok(record
            .secrets
            .remove(id)
            .filter(|s| !s.is_empty())
            .map(Zeroizing::new))
    }

    pub(super) fn remove_vault(&self, id: &str) -> Result<()> {
        let path = self.vault_path();
        if !path.is_file() {
            return Ok(());
        }
        let Some(mut record) = self.load_record()? else {
            return Ok(());
        };
        if let Some(mut removed) = record.secrets.remove(id) {
            removed.zeroize();
            if record.secrets.is_empty() {
                let _ = std::fs::remove_file(&path);
                LLM_SECRET_CACHE.invalidate_path(&path);
            } else {
                self.save_record(&record)?;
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
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("read LLM vault key '{}'", path.display()))?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("LLM vault key '{}' is empty", path.display());
    }
    Ok(Zeroizing::new(trimmed.to_owned()))
}

fn write_secure_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let tmp = parent.join(format!(
        ".{}.tmp.{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("llm"),
        std::process::id()
    ));
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(&tmp)
        .with_context(|| format!("create temp file '{}'", tmp.display()))?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    enforce_secure_file(&tmp);
    std::fs::rename(&tmp, path)
        .with_context(|| format!("rename '{}' -> '{}'", tmp.display(), path.display()))?;
    enforce_secure_file(path);
    Ok(())
}
