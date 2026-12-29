//! LLM profile selection, creation, editing, deletion, and discovered-model persistence.

use bayesian_ssh::services::ai::synthesis::{LlmBackend, LlmProfile, LlmProviderPreset};
use bssh_gui_core::events::ToastLevel;

use crate::app::BsshWorkspace;
use crate::app::helpers::llm_form_from_backend;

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
        let backend_ref = active_profile.as_ref().map(|p| &p.backend).or(self
            .core
            .ai_control
            .llm_backend
            .as_ref());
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
}
