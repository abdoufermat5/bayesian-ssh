//! LLM backend validation, isolated secret storage, and profile persistence.

use bayesian_ssh::services::ai::synthesis::{
    LlmBackend, LlmProfile, LlmProviderPreset, LlmSecretStore, make_profile_id, strip_secret_ref,
    validate_api_key_spec, validate_endpoint_url,
};
use bayesian_ssh::services::inventory::secrets::SECRET_SENTINEL_PREFIX;
use bssh_gui_core::events::ToastLevel;

use super::{default_profile_label, llm_backend_preset_endpoint_model};
use crate::app::BsshWorkspace;

impl BsshWorkspace {
    /// Computes the profile ID that `save_llm_provider_settings()` will upsert.
    /// Guarantees a preset switch can NEVER silently overwrite another provider's profile.
    pub(super) fn pending_profile_id_and_label(
        &self,
        preset: LlmProviderPreset,
        endpoint: &str,
    ) -> (String, String) {
        let same_preset_as_editing = self
            .editing_llm_profile()
            .is_some_and(|p| llm_backend_preset_endpoint_model(&p.backend).0 == preset);

        let label = if same_preset_as_editing {
            self.ai_assistant
                .editing_profile_label
                .clone()
                .filter(|l| !l.trim().is_empty())
                .unwrap_or_else(|| default_profile_label(preset, endpoint))
        } else {
            default_profile_label(preset, endpoint)
        };
        let id = if same_preset_as_editing {
            self.ai_assistant
                .editing_profile_id
                .clone()
                .filter(|i| !i.trim().is_empty())
                .unwrap_or_else(|| make_profile_id(&label, endpoint))
        } else {
            make_profile_id(&label, endpoint)
        };
        (id, label)
    }

    /// Computes the backend reference used to check for an existing stored key:
    /// prefers the explicitly edited profile (so editing an inactive provider never
    /// borrows or clobbers the active provider's key).
    fn key_lookup_backend(&self) -> Option<LlmBackend> {
        if self.ai_assistant.editing_profile_id.is_some() {
            self.editing_llm_profile().map(|p| p.backend)
        } else {
            self.core.ai_control.llm_backend.clone()
        }
    }

    /// Returns the stored `secret:<id>` reference ONLY when the edited profile (or persisted
    /// active backend when no profile is selected) uses the exact same provider preset and
    /// normalized endpoint URL as the form being edited.
    /// Prevents cross-provider API key leaks (e.g., OpenAI -> Groq or Anthropic).
    pub(super) fn matching_existing_secret_ref(
        &self,
        preset: LlmProviderPreset,
        endpoint: &str,
    ) -> Option<String> {
        let norm = |s: &str| s.trim().trim_end_matches('/').to_ascii_lowercase();
        let target_ep = norm(endpoint);
        let lookup = self.key_lookup_backend()?;
        match &lookup {
            LlmBackend::OpenAiCompatible {
                endpoint: ex_ep,
                api_key_env,
                ..
            } if !preset.is_anthropic()
                && LlmProviderPreset::infer_from_endpoint(ex_ep, false) == preset
                && norm(ex_ep) == target_ep
                && strip_secret_ref(api_key_env).is_some() =>
            {
                Some(api_key_env.clone())
            }
            LlmBackend::Anthropic {
                endpoint: ex_ep,
                api_key_env,
                ..
            } if preset.is_anthropic()
                && norm(ex_ep) == target_ep
                && strip_secret_ref(api_key_env).is_some() =>
            {
                Some(api_key_env.clone())
            }
            _ => None,
        }
    }

    /// Builds and validates the backend from the current form fields, storing any newly pasted
    /// API key under an isolated `secret:<profile_id>` entry.
    fn build_backend_from_form(
        &self,
        preset: LlmProviderPreset,
        endpoint: &str,
        model: &str,
        raw_api_key: &str,
        env_var_input: &str,
        profile_id: &str,
    ) -> Result<Option<LlmBackend>, (ToastLevel, String)> {
        match preset {
            LlmProviderPreset::Offline => Ok(self
                .llm_preserve_local_mcp
                .clone()
                .map(|socket_path| LlmBackend::LocalMcp { socket_path })),
            LlmProviderPreset::Ollama => {
                if endpoint.is_empty() || model.is_empty() {
                    return Err((
                        ToastLevel::Warning,
                        "Ollama requires both an endpoint URL and a model name".to_string(),
                    ));
                }
                if let Err(err) = validate_endpoint_url(endpoint) {
                    return Err((ToastLevel::Warning, format!("{err}")));
                }
                Ok(Some(LlmBackend::Ollama {
                    endpoint: endpoint.to_string(),
                    model: model.to_string(),
                }))
            }
            other => {
                if endpoint.is_empty() || model.is_empty() {
                    return Err((
                        ToastLevel::Warning,
                        format!(
                            "{} requires both an endpoint URL and a model name",
                            other.label()
                        ),
                    ));
                }
                if let Err(err) = validate_endpoint_url(endpoint) {
                    return Err((ToastLevel::Warning, format!("{err}")));
                }

                let existing_secret_ref = self.matching_existing_secret_ref(other, endpoint);

                let api_key_spec = if !raw_api_key.is_empty() {
                    let store = LlmSecretStore::new();
                    if let Err(err) = store.set(profile_id, raw_api_key) {
                        return Err((
                            ToastLevel::Error,
                            format!("Failed to store API key securely: {err}"),
                        ));
                    }
                    format!("{SECRET_SENTINEL_PREFIX}{profile_id}")
                } else if !env_var_input.is_empty() {
                    match validate_api_key_spec(env_var_input, !other.is_anthropic()) {
                        Ok(spec) => spec,
                        Err(err) => return Err((ToastLevel::Warning, format!("{err}"))),
                    }
                } else if let Some(existing) = existing_secret_ref {
                    existing
                } else if other.is_anthropic() {
                    return Err((
                        ToastLevel::Warning,
                        "Anthropic requires an API key (paste it in the API Key field or set an env var name)".to_string(),
                    ));
                } else {
                    String::new()
                };

                if other.is_anthropic() {
                    Ok(Some(LlmBackend::Anthropic {
                        endpoint: endpoint.to_string(),
                        model: model.to_string(),
                        api_key_env: api_key_spec,
                    }))
                } else {
                    Ok(Some(LlmBackend::OpenAiCompatible {
                        endpoint: endpoint.to_string(),
                        model: model.to_string(),
                        api_key_env: api_key_spec,
                    }))
                }
            }
        }
    }

    /// Validates and persists the Settings LLM provider form as an isolated `LlmProfile`
    /// in the active workspace's `llm_profiles` list.
    ///
    /// Returns `true` when persistence succeeded.
    pub fn save_llm_provider_settings(&mut self) -> bool {
        let preset = LlmProviderPreset::ALL
            .get(self.llm_provider_kind)
            .copied()
            .unwrap_or(LlmProviderPreset::Offline);
        let endpoint = self.llm_fields[0].value.trim().to_string();
        let model = self.llm_fields[1].value.trim().to_string();
        let raw_api_key = self.llm_fields[2].value.trim().to_string();
        let env_var_input = self.llm_fields[3].value.trim().to_string();
        let (profile_id, profile_label) = self.pending_profile_id_and_label(preset, &endpoint);

        let backend = match self.build_backend_from_form(
            preset,
            &endpoint,
            &model,
            &raw_api_key,
            &env_var_input,
            &profile_id,
        ) {
            Ok(b) => b,
            Err((level, msg)) => {
                self.push_toast_with_level(level, msg);
                return false;
            }
        };

        let ws_name = self.core.active_workspace.clone();
        if preset == LlmProviderPreset::Offline {
            match self.core.ai_control.set_llm_backend(&ws_name, backend) {
                Ok(()) => {
                    self.llm_fields[2].clear();
                    let label = self.core.ai_control.llm_backend_label();
                    self.push_toast_with_level(
                        ToastLevel::Success,
                        format!("Switched workspace '{ws_name}' to {label}"),
                    );
                    return true;
                }
                Err(err) => {
                    self.push_toast_with_level(
                        ToastLevel::Error,
                        format!("Failed to save AI provider: {err}"),
                    );
                    return false;
                }
            }
        }

        let Some(backend) = backend else {
            return false;
        };

        let existing_profile = self
            .core
            .ai_control
            .llm_profiles()
            .into_iter()
            .find(|p| p.id == profile_id);
        let mut models = existing_profile
            .as_ref()
            .map(|p| p.models.clone())
            .unwrap_or_default();
        if let Some(ref existing) = existing_profile {
            let (ex_preset, ex_ep, _) = llm_backend_preset_endpoint_model(&existing.backend);
            if ex_preset == preset
                && ex_ep
                    .trim()
                    .trim_end_matches('/')
                    .eq_ignore_ascii_case(endpoint.trim_end_matches('/'))
            {
                for m in self.core.ai_control.synthesis_state().available_models {
                    if !models.iter().any(|existing_m| existing_m == &m) {
                        models.push(m);
                    }
                }
            }
        }

        let active_id = self.core.ai_control.active_llm_profile_id();
        let make_active = self.ai_assistant.editing_profile_id.is_none()
            || active_id.is_none()
            || active_id.as_deref() == Some(profile_id.as_str());

        let profile = LlmProfile {
            id: profile_id.clone(),
            label: profile_label.clone(),
            backend,
            models,
        };

        match self
            .core
            .ai_control
            .upsert_llm_profile(&ws_name, profile, make_active)
        {
            Ok(()) => {
                self.llm_fields[2].clear();
                self.ai_assistant.editing_profile_id = Some(profile_id);
                self.ai_assistant.editing_profile_label = Some(profile_label.clone());
                self.push_toast_with_level(
                    ToastLevel::Success,
                    format!("Saved AI provider '{profile_label}' for '{ws_name}'"),
                );
                true
            }
            Err(err) => {
                self.push_toast_with_level(
                    ToastLevel::Error,
                    format!("Failed to save AI provider: {err}"),
                );
                false
            }
        }
    }
}
