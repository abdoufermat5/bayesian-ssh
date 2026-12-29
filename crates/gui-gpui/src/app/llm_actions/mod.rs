//! LLM provider settings form state, secure BYOK key storage, and model discovery actions.

mod profiles;
mod save;

use bayesian_ssh::services::ai::synthesis::{LlmBackend, LlmProviderPreset};
use bayesian_ssh::services::inventory::secrets::SECRET_SENTINEL_PREFIX;
use bssh_gui_core::events::ToastLevel;

use super::BsshWorkspace;

pub(super) fn llm_backend_preset_endpoint_model(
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

pub(super) fn default_profile_label(preset: LlmProviderPreset, endpoint: &str) -> String {
    match preset {
        LlmProviderPreset::Ollama | LlmProviderPreset::LmStudio => {
            let host = short_endpoint_snippet(endpoint);
            let lower = host.to_ascii_lowercase();
            if lower.is_empty() || lower.starts_with("127.0.0.1") || lower.starts_with("localhost")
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
