//! Secure BYOK API-key storage and sentinel resolution for LLM providers.
//!
//! Supported values in `api_key_env` (backward-compatible with existing `config.json`):
//! - `"secret:<id>"` (or aliases `"keyring:<id>"` / `"vault:<id>"`): resolved from
//!   [`LlmSecretStore`] (OS keyring first, encrypted AES-256-GCM/Argon2id vault fallback).
//! - `"env:<VAR_NAME>"` or bare `<VAR_NAME>`: resolved from the process environment.
//! - `""`: no API key (allowed for local OpenAI-compatible servers such as LM Studio / vLLM).
//!
//! Raw API keys pasted directly into `api_key_env` are rejected so secrets are never
//! written in plaintext to `config.json`.

mod keyring;
mod vault;

use self::keyring::{keyring_delete_llm, keyring_get_llm, keyring_set_llm};

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tracing::debug;
use zeroize::{Zeroize, Zeroizing};

use crate::services::inventory::secrets::{
    DISABLE_KEYRING_ENV, ENV_SENTINEL_PREFIX, KEYRING_SENTINEL_PREFIX, SECRET_SENTINEL_PREFIX,
    SecretBackend, VAULT_SENTINEL_PREFIX,
};

pub(super) const KEYRING_SERVICE: &str = "bayesian-ssh-llm";
pub(super) const LLM_KEY_FILE: &str = ".llm_key";
pub(super) const LLM_SUBDIR: &str = "llm";
pub(super) const VAULT_RECORD_VERSION: u8 = 1;
pub(super) const MACHINE_KEY_LEN: usize = 32;

const KNOWN_KEY_PREFIXES: &[&str] = &[
    "sk-", "sk-ant-", "gsk_", "AIza", "xai-", "hf_", "pk-", "rk-", "bearer ", "Bearer ",
];

/// Status summary for an LLM provider's configured API key reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiKeyStatus {
    /// No key configured and not required (e.g. Ollama or local OpenAI-compatible server).
    NotRequired,
    /// Key stored securely in the OS keyring.
    StoredKeyring(String),
    /// Key stored securely in the encrypted vault file.
    StoredVault(String),
    /// Referenced secret sentinel has no stored key yet.
    StoredMissing(String),
    /// Environment variable is set and non-empty.
    EnvSet(String),
    /// Environment variable is missing or empty.
    EnvMissing(String),
    /// Value is malformed or appears to be a raw secret instead of a reference.
    Invalid(String),
}

impl ApiKeyStatus {
    /// Returns `true` when credentials are ready (or not required).
    #[must_use]
    pub const fn is_ready(&self) -> bool {
        matches!(
            self,
            Self::NotRequired | Self::StoredKeyring(_) | Self::StoredVault(_) | Self::EnvSet(_)
        )
    }

    /// Concise badge text suitable for CLI and GUI status pills.
    #[must_use]
    pub fn badge_label(&self) -> String {
        match self {
            Self::NotRequired => "NO KEY NEEDED".to_string(),
            Self::StoredKeyring(_) => "KEY: KEYRING".to_string(),
            Self::StoredVault(_) => "KEY: VAULT".to_string(),
            Self::StoredMissing(_) => "KEY: MISSING".to_string(),
            Self::EnvSet(var) => format!("${var}: SET"),
            Self::EnvMissing(var) => format!("${var}: MISSING"),
            Self::Invalid(_) => "KEY: INVALID REF".to_string(),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct StoredLlmSecrets {
    pub(super) version: u8,
    pub(super) secrets: BTreeMap<String, String>,
}

impl Drop for StoredLlmSecrets {
    fn drop(&mut self) {
        for v in self.secrets.values_mut() {
            v.zeroize();
        }
    }
}

/// Manages BYOK LLM API keys across the OS keyring and an encrypted vault file fallback.
#[derive(Clone)]
pub struct LlmSecretStore {
    pub(super) base_dir: PathBuf,
    allow_keyring: bool,
}

impl std::fmt::Debug for LlmSecretStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LlmSecretStore")
            .field("base_dir", &self.base_dir)
            .field("allow_keyring", &self.allow_keyring)
            .finish()
    }
}

impl Default for LlmSecretStore {
    fn default() -> Self {
        Self::new()
    }
}

impl LlmSecretStore {
    /// Create a store rooted at `<config_dir>/bayesian-ssh/credentials`.
    #[must_use]
    pub fn new() -> Self {
        let base_dir = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("bayesian-ssh")
            .join("credentials");
        Self {
            base_dir,
            allow_keyring: !keyring_disabled(),
        }
    }

    /// Create an isolated store rooted at `dir` (useful for tests).
    #[must_use]
    pub fn with_dir(dir: PathBuf, allow_keyring: bool) -> Self {
        Self {
            base_dir: dir,
            allow_keyring,
        }
    }

    /// Store `api_key` under `profile_id`, preferring OS keyring and falling back to vault file.
    pub fn set(&self, profile_id: &str, api_key: &str) -> Result<SecretBackend> {
        let id = validate_profile_id(profile_id)?;
        let secret = Zeroizing::new(api_key.trim().to_owned());
        if secret.is_empty() {
            bail!("API key cannot be empty");
        }

        if self.use_keyring() {
            match keyring_set_llm(id, secret.as_str()) {
                Ok(()) => {
                    let _ = self.remove_vault(id);
                    return Ok(SecretBackend::Keyring);
                }
                Err(err) => {
                    debug!(
                        profile_id = id,
                        error = %err,
                        "OS keyring unavailable for LLM API key; using encrypted vault file"
                    );
                }
            }
        }

        self.set_vault(id, secret.as_str())?;
        Ok(SecretBackend::VaultFile)
    }

    /// Retrieve the stored API key and which backend holds it.
    pub fn get_with_backend(
        &self,
        profile_id: &str,
    ) -> Result<Option<(Zeroizing<String>, SecretBackend)>> {
        let id = validate_profile_id(profile_id)?;

        if self.use_keyring() {
            match keyring_get_llm(id) {
                Ok(Some(secret)) if !secret.is_empty() => {
                    return Ok(Some((secret, SecretBackend::Keyring)));
                }
                Ok(_) => {}
                Err(err) => {
                    debug!(
                        profile_id = id,
                        error = %err,
                        "OS keyring lookup failed for LLM API key; checking encrypted vault file"
                    );
                }
            }
        }

        Ok(self.get_vault(id)?.map(|s| (s, SecretBackend::VaultFile)))
    }

    /// Retrieve the stored API key value, if any.
    pub fn get(&self, profile_id: &str) -> Result<Option<Zeroizing<String>>> {
        Ok(self.get_with_backend(profile_id)?.map(|(s, _)| s))
    }

    /// Delete any stored API key for `profile_id` from both backends.
    pub fn delete(&self, profile_id: &str) -> Result<()> {
        let id = validate_profile_id(profile_id)?;
        if self.use_keyring() {
            let _ = keyring_delete_llm(id);
        }
        self.remove_vault(id)
    }

    fn use_keyring(&self) -> bool {
        self.allow_keyring && !keyring_disabled()
    }
}

/// Computes a stable, filesystem-safe secret profile ID for a provider + endpoint pair.
#[must_use]
pub fn provider_secret_id(provider_slug: &str, endpoint: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(provider_slug.as_bytes());
    hasher.update(b":");
    hasher.update(endpoint.trim().trim_end_matches('/').as_bytes());
    let digest = hasher.finalize();
    let short_hex: String = digest.iter().take(4).map(|b| format!("{b:02x}")).collect();
    let slug: String = provider_slug
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    format!("{slug}-{short_hex}")
}

/// Extracts the secret profile ID if `spec` uses `secret:`, `keyring:`, or `vault:`.
#[must_use]
pub fn strip_secret_ref(spec: &str) -> Option<&str> {
    let trimmed = spec.trim();
    trimmed
        .strip_prefix(SECRET_SENTINEL_PREFIX)
        .or_else(|| trimmed.strip_prefix(KEYRING_SENTINEL_PREFIX))
        .or_else(|| trimmed.strip_prefix(VAULT_SENTINEL_PREFIX))
}

/// Returns `true` if `name` is a syntactically valid POSIX environment variable name.
#[must_use]
pub fn is_valid_env_var_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Heuristic check to catch users accidentally pasting a raw API key into an env-var field.
#[must_use]
pub fn looks_like_raw_api_key(value: &str) -> bool {
    let trimmed = value.trim();
    if KNOWN_KEY_PREFIXES
        .iter()
        .any(|prefix| trimmed.starts_with(prefix))
    {
        return true;
    }
    trimmed.len() >= 32 && trimmed.chars().any(|c| c.is_ascii_lowercase() || c == '-')
}

/// Validate an env-var-or-sentinel specification before saving it into `config.json`.
pub fn validate_api_key_spec(spec: &str, allow_empty: bool) -> Result<String> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        if allow_empty {
            return Ok(String::new());
        }
        bail!("provide an API key or environment variable name");
    }
    if let Some(id) = strip_secret_ref(trimmed) {
        let valid = validate_profile_id(id)?;
        return Ok(format!("{SECRET_SENTINEL_PREFIX}{valid}"));
    }
    if let Some(var) = trimmed.strip_prefix(ENV_SENTINEL_PREFIX) {
        let var = var.trim();
        if looks_like_raw_api_key(var) || !is_valid_env_var_name(var) {
            bail!(
                "invalid environment variable name '{var}'; paste raw API keys into the API Key field instead"
            );
        }
        return Ok(var.to_string());
    }
    if looks_like_raw_api_key(trimmed) {
        bail!(
            "refusing to save what looks like a raw API key in config.json; paste it into the masked API Key field (stored in OS keyring / encrypted vault)"
        );
    }
    if !is_valid_env_var_name(trimmed) {
        bail!(
            "invalid API key reference '{trimmed}'; expected an env var name like OPENAI_API_KEY"
        );
    }
    Ok(trimmed.to_string())
}

/// Resolve an `api_key_env` spec from [`LlmSecretStore`] or process environment.
///
/// Returns `Ok(None)` when `spec` is empty (and `allow_empty` is `true`).
pub fn resolve_api_key_spec(
    spec: &str,
    store: &LlmSecretStore,
    allow_empty: bool,
) -> Result<Option<Zeroizing<String>>> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        if allow_empty {
            return Ok(None);
        }
        bail!("missing API key: configure a key in Settings -> AI & LLM");
    }

    if let Some(id) = strip_secret_ref(trimmed) {
        let Some(secret) = store.get(id)? else {
            bail!(
                "no API key stored for '{trimmed}'; open Settings -> AI & LLM and enter your API key"
            );
        };
        if secret.trim().is_empty() {
            bail!("stored API key for '{trimmed}' is empty");
        }
        return Ok(Some(secret));
    }

    let var = trimmed
        .strip_prefix(ENV_SENTINEL_PREFIX)
        .map(str::trim)
        .unwrap_or(trimmed);

    if looks_like_raw_api_key(var) {
        bail!(
            "config.json contains a raw-looking API key instead of an env var name or secret reference; remove it and save your key via Settings -> AI & LLM"
        );
    }
    if !is_valid_env_var_name(var) {
        bail!("invalid API key environment variable name '{var}'");
    }

    let val = std::env::var(var).with_context(|| {
        format!(
            "missing API key in environment variable {var} (note: GUI apps often do not inherit shell exports; paste the key in Settings -> AI & LLM)"
        )
    })?;
    if val.trim().is_empty() {
        bail!("environment variable {var} is set but empty");
    }
    Ok(Some(Zeroizing::new(val)))
}

/// Describe the readiness of `spec` without revealing any secret material.
#[must_use]
pub fn inspect_api_key_spec(spec: &str, store: &LlmSecretStore, allow_empty: bool) -> ApiKeyStatus {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return if allow_empty {
            ApiKeyStatus::NotRequired
        } else {
            ApiKeyStatus::StoredMissing("none".to_string())
        };
    }

    if let Some(id) = strip_secret_ref(trimmed) {
        return match store.get_with_backend(id) {
            Ok(Some((_, SecretBackend::Keyring))) => ApiKeyStatus::StoredKeyring(id.to_string()),
            Ok(Some((_, SecretBackend::VaultFile))) => ApiKeyStatus::StoredVault(id.to_string()),
            _ => ApiKeyStatus::StoredMissing(id.to_string()),
        };
    }

    let var = trimmed
        .strip_prefix(ENV_SENTINEL_PREFIX)
        .map(str::trim)
        .unwrap_or(trimmed);

    if looks_like_raw_api_key(var) || !is_valid_env_var_name(var) {
        return ApiKeyStatus::Invalid("Expected env var name or secret: ref".to_string());
    }

    let present = std::env::var(var)
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false);
    if present {
        ApiKeyStatus::EnvSet(var.to_string())
    } else {
        ApiKeyStatus::EnvMissing(var.to_string())
    }
}

fn validate_profile_id(id: &str) -> Result<&str> {
    let trimmed = id.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed.contains("..")
    {
        bail!("invalid LLM secret profile id '{trimmed}'");
    }
    Ok(trimmed)
}

fn keyring_disabled() -> bool {
    std::env::var(DISABLE_KEYRING_ENV)
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false)
}
