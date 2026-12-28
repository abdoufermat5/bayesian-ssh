use super::{
    ENV_SENTINEL_PREFIX, KNOWN_SECRET_FIELDS, SECRET_SENTINEL_PREFIX, SourceSecretStore,
    is_secret_sentinel, strip_store_sentinel,
};
use anyhow::{Result, anyhow, bail};
use uuid::Uuid;
use zeroize::Zeroizing;

impl SourceSecretStore {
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
}
