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

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use tracing::debug;
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

use crate::config::{AppConfig, enforce_secure_file, ensure_secure_dir};
use crate::services::credentials::CREDENTIAL_PASSPHRASE_ENV;
use crate::services::crypto;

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

const KEYRING_SERVICE: &str = "bayesian-ssh";
const KEYRING_TIMEOUT: Duration = Duration::from_secs(3);
const VAULT_RECORD_VERSION: u8 = 1;
const SOURCE_KEY_FILE: &str = ".source_key";
const SOURCES_SUBDIR: &str = "sources";
const MACHINE_KEY_LEN: usize = 32;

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
struct StoredSourceSecrets {
    version: u8,
    secrets: BTreeMap<String, String>,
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

        self.get_vault_field(source_id, field)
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
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => {
                Err(err).with_context(|| format!("delete source secret file '{}'", path.display()))
            }
        }
    }

    /// Resolve a secret field from a source's JSON configuration object.
    ///
    /// - `"env:<VAR>"`: reads `VAR` from the environment (error if unset/empty).
    /// - `"secret:<f>"`, `"keyring:<f>"`, `"vault:<f>"`: reads `<f>` from this store.
    /// - Any other non-empty string: returned as legacy plaintext.
    pub fn resolve_config_secret(
        &self,
        source_id: Uuid,
        config: &serde_json::Value,
        field: &str,
    ) -> Result<Option<Zeroizing<String>>> {
        let Some(raw) = config.get(field).and_then(serde_json::Value::as_str) else {
            return Ok(None);
        };
        if raw.is_empty() {
            return Ok(None);
        }

        if let Some(var_name) = raw.strip_prefix(ENV_SENTINEL_PREFIX) {
            let var_name = var_name.trim();
            if var_name.is_empty() {
                bail!("secret reference for '{field}' has an empty env variable name");
            }
            let value = std::env::var(var_name).map_err(|_| {
                anyhow!(
                    "environment variable '{var_name}' referenced by source secret '{field}' is not set"
                )
            })?;
            if value.is_empty() {
                bail!(
                    "environment variable '{var_name}' referenced by source secret '{field}' is empty"
                );
            }
            return Ok(Some(Zeroizing::new(value)));
        }

        if let Some(target_field) = strip_store_sentinel(raw) {
            let lookup_field = if target_field.is_empty() {
                field
            } else {
                target_field
            };
            return self.get(source_id, lookup_field);
        }

        // Legacy plaintext secret.
        Ok(Some(Zeroizing::new(raw.to_owned())))
    }

    /// Move plaintext secret values for `secret_fields` into this store and
    /// replace them in `config` with `"secret:<field>"`.
    ///
    /// Leaves empty strings, `"env:..."`, `"secret:..."`, `"keyring:..."`, and
    /// `"vault:..."` untouched. Returns `true` if `config` was modified.
    pub fn store_and_redact_config(
        &self,
        source_id: Uuid,
        config: &mut serde_json::Value,
        secret_fields: &[&str],
    ) -> Result<bool> {
        let Some(obj) = config.as_object_mut() else {
            return Ok(false);
        };

        let mut changed = false;
        for &field in secret_fields {
            let plaintext = match obj.get(field).and_then(serde_json::Value::as_str) {
                Some(raw) if !raw.is_empty() && !is_secret_sentinel(raw) => {
                    Zeroizing::new(raw.to_owned())
                }
                _ => continue,
            };

            self.set(source_id, field, plaintext.as_str())?;
            obj.insert(
                field.to_owned(),
                serde_json::Value::String(format!("{SECRET_SENTINEL_PREFIX}{field}")),
            );
            changed = true;
        }

        Ok(changed)
    }

    /// Migrate known plaintext secret keys ([`KNOWN_SECRET_FIELDS`]) out of
    /// `config` into this store.
    ///
    /// Returns `Ok(Some(sanitized_config))` when at least one field was moved
    /// so the caller can persist the redacted JSON, or `Ok(None)` if nothing
    /// needed migration.
    pub fn migrate_plaintext_secrets(
        &self,
        source_id: Uuid,
        config: &serde_json::Value,
    ) -> Result<Option<serde_json::Value>> {
        let mut sanitized = config.clone();
        if self.store_and_redact_config(source_id, &mut sanitized, KNOWN_SECRET_FIELDS)? {
            Ok(Some(sanitized))
        } else {
            Ok(None)
        }
    }

    fn use_keyring(&self) -> bool {
        self.allow_keyring && !keyring_disabled_by_env()
    }

    fn sources_dir(&self) -> PathBuf {
        self.base_dir.join(SOURCES_SUBDIR)
    }

    fn source_vault_path(&self, source_id: Uuid) -> PathBuf {
        self.sources_dir().join(format!("{source_id}.enc"))
    }

    fn machine_key_path(&self) -> PathBuf {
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
        let encrypted = std::fs::read(&path)
            .with_context(|| format!("read source secret vault '{}'", path.display()))?;
        let plaintext = Zeroizing::new(
            crypto::decrypt_data(&encrypted, passphrase.as_str()).with_context(|| {
                format!(
                    "decrypt source secret vault '{}' (wrong passphrase or key?)",
                    path.display()
                )
            })?,
        );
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
        write_secure_file(&self.source_vault_path(source_id), &encrypted)
    }

    fn set_vault_field(&self, source_id: Uuid, field: &str, value: &str) -> Result<()> {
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

    fn get_vault_field(&self, source_id: Uuid, field: &str) -> Result<Option<Zeroizing<String>>> {
        let Some(mut record) = self.load_vault_record(source_id)? else {
            return Ok(None);
        };
        Ok(record
            .secrets
            .remove(field)
            .filter(|s| !s.is_empty())
            .map(Zeroizing::new))
    }

    fn remove_vault_field(&self, source_id: Uuid, field: &str) -> Result<()> {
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
            } else {
                self.save_vault_record(source_id, &record)?;
            }
        }
        Ok(())
    }
}

/// Returns `true` if `value` is a secret sentinel (`secret:`, `keyring:`,
/// `vault:`, or `env:`).
#[must_use]
pub fn is_secret_sentinel(value: &str) -> bool {
    value.starts_with(ENV_SENTINEL_PREFIX) || strip_store_sentinel(value).is_some()
}

fn strip_store_sentinel(value: &str) -> Option<&str> {
    value
        .strip_prefix(SECRET_SENTINEL_PREFIX)
        .or_else(|| value.strip_prefix(KEYRING_SENTINEL_PREFIX))
        .or_else(|| value.strip_prefix(VAULT_SENTINEL_PREFIX))
}

fn validate_field_name(field: &str) -> Result<&str> {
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

struct CmdOutput {
    status: std::process::ExitStatus,
    stdout: Zeroizing<Vec<u8>>,
    stderr: Vec<u8>,
}

/// Run an OS keyring helper with a strict timeout, optional stdin payload, and
/// threaded pipe draining so locked daemons or large output never hang.
fn run_keyring_command(bin: &str, args: &[&str], stdin_data: Option<&[u8]>) -> Result<CmdOutput> {
    let mut child = Command::new(bin)
        .args(args)
        .stdin(if stdin_data.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("spawn keyring helper `{bin}`"))?;

    if let (Some(data), Some(mut stdin)) = (stdin_data, child.stdin.take()) {
        // Write secret strictly via stdin (never argv) and close so tool sees EOF.
        let owned = Zeroizing::new(data.to_vec());
        std::thread::spawn(move || {
            let _ = stdin.write_all(&owned);
            let _ = stdin.flush();
        });
    }

    let mut stdout = child.stdout.take().expect("stdout is piped");
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let out_reader = std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = Zeroizing::new(Vec::new());
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let err_reader = std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf);
        buf
    });

    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() >= KEYRING_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            let _ = out_reader.join();
            let _ = err_reader.join();
            bail!(
                "keyring helper `{bin}` timed out after {:?}",
                KEYRING_TIMEOUT
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    };

    let stdout = out_reader
        .join()
        .unwrap_or_else(|_| Zeroizing::new(Vec::new()));
    let stderr = err_reader.join().unwrap_or_default();

    Ok(CmdOutput {
        status,
        stdout,
        stderr,
    })
}

#[cfg(target_os = "linux")]
fn keyring_set(source_id: Uuid, field: &str, value: &str) -> Result<()> {
    let source_str = source_id.to_string();
    let out = run_keyring_command(
        "secret-tool",
        &[
            "store",
            "--label=bssh source secret",
            "service",
            KEYRING_SERVICE,
            "source",
            &source_str,
            "field",
            field,
        ],
        Some(value.as_bytes()),
    )?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!("secret-tool store failed: {}", stderr.trim());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn keyring_get(source_id: Uuid, field: &str) -> Result<Option<Zeroizing<String>>> {
    let source_str = source_id.to_string();
    let out = run_keyring_command(
        "secret-tool",
        &[
            "lookup",
            "service",
            KEYRING_SERVICE,
            "source",
            &source_str,
            "field",
            field,
        ],
        None,
    )?;
    if out.status.success() {
        let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
        if s.ends_with('\n') {
            s.pop();
        }
        if s.ends_with('\r') {
            s.pop();
        }
        return Ok(if s.is_empty() {
            None
        } else {
            Some(Zeroizing::new(s))
        });
    }
    // secret-tool returns exit code 1 with empty stderr when the entry is absent.
    if out.status.code() == Some(1) && out.stderr.is_empty() {
        return Ok(None);
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    bail!("secret-tool lookup failed: {}", stderr.trim())
}

#[cfg(target_os = "linux")]
fn keyring_clear_source(source_id: Uuid) -> Result<()> {
    let source_str = source_id.to_string();
    let out = run_keyring_command(
        "secret-tool",
        &["clear", "service", KEYRING_SERVICE, "source", &source_str],
        None,
    )?;
    if !out.status.success() && out.status.code() != Some(1) {
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!("secret-tool clear failed: {}", stderr.trim());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn macos_account(source_id: Uuid, field: &str) -> String {
    format!("source:{source_id}:{field}")
}

#[cfg(target_os = "macos")]
fn keyring_set(source_id: Uuid, field: &str, value: &str) -> Result<()> {
    // Use `security -i` so the secret is fed over stdin and never exposed in argv.
    if value.contains(['\n', '\r', '\0']) {
        bail!("secret contains control characters unsupported by security -i");
    }
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    let account = macos_account(source_id, field);
    let script = Zeroizing::new(format!(
        "add-generic-password -U -s \"{KEYRING_SERVICE}\" -a \"{account}\" -w \"{escaped}\"\n"
    ));
    let out = run_keyring_command("security", &["-i"], Some(script.as_bytes()))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!("security add-generic-password failed: {}", stderr.trim());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn keyring_get(source_id: Uuid, field: &str) -> Result<Option<Zeroizing<String>>> {
    let account = macos_account(source_id, field);
    let out = run_keyring_command(
        "security",
        &[
            "find-generic-password",
            "-w",
            "-s",
            KEYRING_SERVICE,
            "-a",
            &account,
        ],
        None,
    )?;
    if out.status.success() {
        let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
        if s.ends_with('\n') {
            s.pop();
        }
        return Ok(if s.is_empty() {
            None
        } else {
            Some(Zeroizing::new(s))
        });
    }
    // Exit status 44 is errSecItemNotFound on macOS.
    if out.status.code() == Some(44) {
        return Ok(None);
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    bail!("security find-generic-password failed: {}", stderr.trim())
}

#[cfg(target_os = "macos")]
fn keyring_clear_source(source_id: Uuid) -> Result<()> {
    for &field in KNOWN_SECRET_FIELDS {
        let account = macos_account(source_id, field);
        let _ = run_keyring_command(
            "security",
            &[
                "delete-generic-password",
                "-s",
                KEYRING_SERVICE,
                "-a",
                &account,
            ],
            None,
        );
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn keyring_set(_source_id: Uuid, _field: &str, _value: &str) -> Result<()> {
    bail!("OS keyring backend is not supported on this platform")
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn keyring_get(_source_id: Uuid, _field: &str) -> Result<Option<Zeroizing<String>>> {
    bail!("OS keyring backend is not supported on this platform")
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn keyring_clear_source(_source_id: Uuid) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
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
}
