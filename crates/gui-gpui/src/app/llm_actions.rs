//! LLM provider settings form state, secure BYOK key storage, and model discovery actions.

use bayesian_ssh::services::ai::synthesis::{
    LlmBackend, LlmProfile, LlmProviderPreset, LlmSecretStore, make_profile_id, strip_secret_ref,
    validate_api_key_spec, validate_endpoint_url,
};
use bayesian_ssh::services::inventory::secrets::SECRET_SENTINEL_PREFIX;
use bssh_gui_core::events::ToastLevel;

use super::BsshWorkspace;
use super::helpers::llm_form_from_backend;

fn llm_backend_preset_endpoint_model(
    backend: &LlmBackend,
) -> (LlmProviderPreset, String, String) {
    match backend {
        LlmBackend::Ollama { endpoint, model } => {
            (LlmProviderPreset::Ollama, endpoint.clone(), model.clone())
        }
        LlmBackend::Anthropic {
            endpoint, model, ..
        } => (
            LlmProviderPreset::Anthropic,
            endpoint.clone(),
            model.clone(),
        ),
        LlmBackend::OpenAiCompatible {
            endpoint, model, ..
        } => (
            LlmProviderPreset::infer_from_endpoint(endpoint, false),
            endpoint.clone(),
            model.clone(),
        ),
        LlmBackend::LocalMcp { socket_path } => (
            LlmProviderPreset::Offline,
            socket_path.display().to_string(),
            String::new(),
        ),
    }
}

fn short_endpoint_snippet(endpoint: &str) -> String {
    let trimmed = endpoint
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/');
    let host_part = trimmed.split('/').next().unwrap_or(trimmed);
    if host_part.is_empty() {
        trimmed.to_string()
    } else {
        host_part.to_string()
    }
}

fn default_profile_label(preset: LlmProviderPreset, endpoint: &str) -> String {
    match preset {
        LlmProviderPreset::Ollama | LlmProviderPreset::LmStudio => {
            let host = short_endpoint_snippet(endpoint);
            let lower = host.to_ascii_lowercase();
            if lower.is_empty()
                || lower.starts_with("127.0.0.1")
                || lower.starts_with("localhost")
            {
                preset.label().to_string()
            } else {
                format!("{} ({host})", preset.label())
            }
        }
        LlmProviderPreset::Custom => {
            let host = short_endpoint_snippet(endpoint);
            if host.is_empty() {
                "Custom".to_string()
            } else {
                host
            }
        }
        other => other.label().to_string(),
    }
}

impl BsshWorkspace {
    /// Returns the saved profile currently being edited, if any.
    pub(crate) fn editing_llm_profile(&self) -> Option<LlmProfile> {
        let id = self.ai_assistant.editing_profile_id.as_deref()?;
        self.core
            .ai_control
            .llm_profiles()
            .into_iter()
            .find(|p| p.id == id)
    }

    /// Synchronizes the Settings LLM provider form inputs from the active profile
    /// (falling back to `self.core.ai_control.llm_backend`).
    pub fn sync_llm_form_from_core(&mut self) {
        let active_profile = self
            .core
            .ai_control
            .active_llm_profile_id()
            .and_then(|aid| {
                self.core
                    .ai_control
                    .llm_profiles()
                    .into_iter()
                    .find(|p| p.id == aid)
            });
        let backend_ref = active_profile
            .as_ref()
            .map(|p| &p.backend)
            .or(self.core.ai_control.llm_backend.as_ref());
        let (kind, fields) = llm_form_from_backend(backend_ref);
        self.llm_preserve_local_mcp = match backend_ref {
            Some(LlmBackend::LocalMcp { socket_path }) => Some(socket_path.clone()),
            _ => None,
        };
        self.llm_provider_kind = kind;
        self.llm_fields = fields;
        self.ai_assistant.editing_profile_id = active_profile.as_ref().map(|p| p.id.clone());
        self.ai_assistant.editing_profile_label = active_profile.map(|p| p.label);
    }

    /// Resets the editor form so the user can add a brand-new provider without modifying saved ones.
    pub fn start_new_llm_provider(&mut self) {
        self.ai_assistant.editing_profile_id = None;
        self.ai_assistant.editing_profile_label = None;
        self.llm_preserve_local_mcp = None;
        self.llm_drafts.clear();
        self.llm_active_field = None;
        let ollama_idx = LlmProviderPreset::ALL
            .iter()
            .position(|&p| p == LlmProviderPreset::Ollama)
            .unwrap_or(1);
        let preset = LlmProviderPreset::ALL[ollama_idx];
        self.llm_provider_kind = ollama_idx;
        self.llm_fields[0].set_value(preset.default_endpoint());
        self.llm_fields[1].set_value(preset.default_model());
        self.llm_fields[2].clear();
        self.llm_fields[3].set_value(preset.default_env_var());
    }

    /// Loads a saved provider profile into the editor form without modifying other profiles or active state.
    pub fn edit_llm_profile(&mut self, profile_id: &str) {
        let Some(profile) = self
            .core
            .ai_control
            .llm_profiles()
            .into_iter()
            .find(|p| p.id == profile_id)
        else {
            return;
        };
        let (kind, fields) = llm_form_from_backend(Some(&profile.backend));
        self.llm_preserve_local_mcp = match &profile.backend {
            LlmBackend::LocalMcp { socket_path } => Some(socket_path.clone()),
            _ => None,
        };
        self.llm_drafts.clear();
        self.llm_active_field = None;
        self.llm_provider_kind = kind;
        self.llm_fields = fields;
        self.ai_assistant.editing_profile_id = Some(profile.id);
        self.ai_assistant.editing_profile_label = Some(profile.label);
    }

    /// Marks a saved provider profile as the workspace's active global provider.
    pub fn activate_llm_profile(&mut self, profile_id: &str) {
        let ws_name = self.core.active_workspace.clone();
        match self
            .core
            .ai_control
            .select_llm_profile(&ws_name, profile_id)
        {
            Ok(()) => {
                self.sync_llm_form_from_core();
                let label = self.core.ai_control.llm_backend_label();
                self.push_toast_with_level(
                    ToastLevel::Success,
                    format!("Activated AI provider: {label}"),
                );
            }
            Err(err) => {
                self.push_toast_with_level(
                    ToastLevel::Error,
                    format!("Failed to activate AI provider: {err}"),
                );
            }
        }
    }

    /// Removes a saved provider profile from the active workspace.
    pub fn delete_llm_profile(&mut self, profile_id: &str) {
        let ws_name = self.core.active_workspace.clone();
        match self
            .core
            .ai_control
            .delete_llm_profile(&ws_name, profile_id)
        {
            Ok(()) => {
                if self.ai_assistant.editing_profile_id.as_deref() == Some(profile_id) {
                    self.ai_assistant.editing_profile_id = None;
                    self.ai_assistant.editing_profile_label = None;
                    self.sync_llm_form_from_core();
                }
                self.push_toast_with_level(ToastLevel::Info, "Deleted AI provider profile");
            }
            Err(err) => {
                self.push_toast_with_level(
                    ToastLevel::Error,
                    format!("Failed to delete AI provider: {err}"),
                );
            }
        }
    }

    /// Saves the currently discovered model list onto the edited (or active) provider profile.
    pub fn save_discovered_models_to_profile(&mut self, show_toast: bool) {
        let discovered = self.core.ai_control.synthesis_state().available_models;
        if discovered.is_empty() {
            return;
        }
        let target_id = self
            .ai_assistant
            .editing_profile_id
            .clone()
            .or_else(|| self.core.ai_control.active_llm_profile_id());
        let Some(profile_id) = target_id else {
            return;
        };
        let ws_name = self.core.active_workspace.clone();
        let count = discovered.len();
        match self
            .core
            .ai_control
            .set_profile_models(&ws_name, &profile_id, discovered)
        {
            Ok(()) => {
                if show_toast {
                    self.push_toast_with_level(
                        ToastLevel::Success,
                        format!("Saved {count} models to provider profile"),
                    );
                }
            }
            Err(err) => {
                if show_toast {
                    self.push_toast_with_level(
                        ToastLevel::Error,
                        format!("Failed to save models: {err}"),
                    );
                }
            }
        }
    }

    /// Computes the profile ID that `save_llm_provider_settings()` will upsert.
    /// Guarantees a preset switch can NEVER silently overwrite another provider's profile.
    fn pending_profile_id_and_label(&self, preset: LlmProviderPreset, endpoint: &str) -> (String, String) {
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

    /// Switches the selected LLM provider preset while preserving edits per preset.
    pub fn select_llm_provider_kind(&mut self, kind: usize) {
        let max_idx = LlmProviderPreset::ALL.len().saturating_sub(1);
        let next = kind.min(max_idx);
        let prev = self.llm_provider_kind;
        if prev != next {
            self.llm_drafts.insert(
                prev,
                (
                    self.llm_fields[0].value.clone(),
                    self.llm_fields[1].value.clone(),
                    self.llm_fields[3].value.clone(),
                ),
            );
        }
        self.llm_provider_kind = next;
        self.llm_active_field = None;
        self.llm_fields[2].clear();
        let preset = LlmProviderPreset::ALL[next];
        if prev != next {
            // Switching provider preset must detach from any previously edited profile of a
            // different provider so saving creates/updates that provider cleanly instead of
            // overwriting the old profile's label & model list with a mismatched endpoint/key.
            let matches_editing = self
                .editing_llm_profile()
                .is_some_and(|p| llm_backend_preset_endpoint_model(&p.backend).0 == preset);
            if !matches_editing {
                self.ai_assistant.editing_profile_id = None;
                self.ai_assistant.editing_profile_label = None;
            }
        }
        if preset != LlmProviderPreset::Offline {
            self.llm_preserve_local_mcp = None;
        }
        if let Some((ep, model, env)) = self.llm_drafts.get(&next).cloned() {
            self.llm_fields[0].set_value(ep);
            self.llm_fields[1].set_value(model);
            self.llm_fields[3].set_value(env);
        } else if preset != LlmProviderPreset::Offline {
            self.llm_fields[0].set_value(preset.default_endpoint());
            self.llm_fields[1].set_value(preset.default_model());
            self.llm_fields[3].set_value(preset.default_env_var());
        }
    }

    /// Computes the active `api_key_env` spec for the currently edited form without saving.
    pub fn current_llm_key_spec_preview(&self) -> Option<String> {
        let preset = LlmProviderPreset::ALL
            .get(self.llm_provider_kind)
            .copied()
            .unwrap_or(LlmProviderPreset::Offline);
        if !preset.needs_api_key_field() {
            return None;
        }
        let env_field = self.llm_fields[3].value.trim();
        let endpoint = self.llm_fields[0].value.trim();
        if !self.llm_fields[2].value.trim().is_empty() {
            let (profile_id, _) = self.pending_profile_id_and_label(preset, endpoint);
            return Some(format!("{SECRET_SENTINEL_PREFIX}{profile_id}"));
        }
        if !env_field.is_empty() {
            return Some(env_field.to_string());
        }
        if let Some(existing_ref) = self.matching_existing_secret_ref(preset, endpoint) {
            return Some(existing_ref);
        }
        Some(String::new())
    }

    /// Returns the stored `secret:<id>` reference ONLY when the edited profile (or persisted
    /// active backend when no profile is selected) uses the exact same provider preset and
    /// normalized endpoint URL as the form being edited.
    /// Prevents cross-provider API key leaks (e.g., OpenAI -> Groq or Anthropic).
    fn matching_existing_secret_ref(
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
                && ex_ep.trim().trim_end_matches('/').eq_ignore_ascii_case(endpoint.trim_end_matches('/'))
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

    /// Removes any keyring/vault API key associated with the currently edited (or active) LLM profile.
    pub fn clear_llm_stored_key(&mut self) {
        let edited_profile = self.editing_llm_profile();
        let existing_backend = edited_profile
            .as_ref()
            .map(|p| p.backend.clone())
            .or_else(|| self.core.ai_control.llm_backend.clone());
        let Some(existing) = existing_backend else {
            return;
        };
        let (spec, cleared_backend, switched_to_offline) = match existing {
            LlmBackend::OpenAiCompatible {
                endpoint,
                model,
                api_key_env,
            } => (
                api_key_env,
                Some(LlmBackend::OpenAiCompatible {
                    endpoint,
                    model,
                    api_key_env: String::new(),
                }),
                false,
            ),
            LlmBackend::Anthropic { api_key_env, .. } => {
                // Anthropic cannot operate without an API key; fall back to Offline
                // instead of persisting an invalid empty-key Anthropic configuration.
                (api_key_env, None, true)
            }
            _ => return,
        };
        if let Err(err) = self.core.ai_control.clear_llm_api_key(&spec) {
            self.push_toast_with_level(
                ToastLevel::Error,
                format!("Failed to clear stored LLM API key: {err}"),
            );
            return;
        }
        let ws_name = self.core.active_workspace.clone();
        if let Some(mut profile) = edited_profile {
            if let Some(new_backend) = cleared_backend {
                profile.backend = new_backend;
                let make_active = self.core.ai_control.active_llm_profile_id().as_deref()
                    == Some(profile.id.as_str());
                if let Err(err) =
                    self.core
                        .ai_control
                        .upsert_llm_profile(&ws_name, profile, make_active)
                {
                    self.push_toast_with_level(
                        ToastLevel::Error,
                        format!("Key deleted, but failed to update profile: {err}"),
                    );
                    return;
                }
            } else if let Err(err) = self
                .core
                .ai_control
                .delete_llm_profile(&ws_name, &profile.id)
            {
                self.push_toast_with_level(
                    ToastLevel::Error,
                    format!("Key deleted, but failed to remove Anthropic profile: {err}"),
                );
                return;
            } else {
                self.ai_assistant.editing_profile_id = None;
                self.ai_assistant.editing_profile_label = None;
                self.sync_llm_form_from_core();
            }
        } else if let Err(err) = self
            .core
            .ai_control
            .set_llm_backend(&ws_name, cleared_backend)
        {
            self.push_toast_with_level(
                ToastLevel::Error,
                format!("Key deleted, but failed to update provider config: {err}"),
            );
            self.sync_llm_form_from_core();
            return;
        }
        if switched_to_offline {
            self.push_toast_with_level(
                ToastLevel::Warning,
                "Cleared Anthropic API key (Anthropic requires a key)",
            );
        } else {
            self.push_toast_with_level(ToastLevel::Info, "Cleared stored LLM API key");
        }
    }

    /// Saves the current form and fetches available models from the edited (or active) provider.
    pub fn fetch_llm_models(&mut self) {
        if !self.save_llm_provider_settings() {
            return;
        }
        let target_backend = self
            .editing_llm_profile()
            .map(|p| p.backend)
            .or_else(|| self.core.ai_control.llm_backend.clone());
        if let Some(backend) = target_backend {
            self.core.ai_control.fetch_llm_models_async(backend);
        }
    }
}
