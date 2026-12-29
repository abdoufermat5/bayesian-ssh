//! Saved multi-provider LLM profile CRUD, persistence, and label normalization.

use anyhow::{Result, anyhow};
use bayesian_ssh::config::{AiConfig, AppConfig};
use bayesian_ssh::services::ai::synthesis::{
    LlmBackend, LlmProfile, LlmProviderPreset, backend_display_label, make_profile_id,
};

use crate::ai_control::AiControlPlane;
use crate::events::CoreEvent;

impl AiControlPlane {
    /// Reloads saved multi-provider LLM profiles from the workspace `config.json`.
    pub(in crate::ai_control) fn refresh_llm_profiles(&mut self, workspace: &str) {
        if let Ok(config) = AppConfig::load(Some(workspace.to_string())) {
            self.load_llm_profiles_from_ai_config(&config.ai);
        }
    }

    /// Populates `llm_profiles`, `active_llm_profile_id`, and `llm_backend` from `AiConfig`.
    ///
    /// If `ai_cfg.llm_profiles` is empty and a legacy single `ai_cfg.llm_backend` is configured,
    /// synthesizes one in-memory [`LlmProfile`] and marks it active.
    pub(in crate::ai_control) fn load_llm_profiles_from_ai_config(&mut self, ai_cfg: &AiConfig) {
        if !ai_cfg.llm_profiles.is_empty() {
            self.llm_profiles = ai_cfg.llm_profiles.clone();
            let resolved_active_id = match ai_cfg.active_llm_profile_id.as_deref() {
                Some(id) if self.llm_profiles.iter().any(|p| p.id == id) => Some(id.to_string()),
                Some(_) => self.llm_profiles.first().map(|p| p.id.clone()),
                None => ai_cfg.llm_backend.as_ref().and_then(|legacy| {
                    self.llm_profiles
                        .iter()
                        .find(|p| &p.backend == legacy)
                        .map(|p| p.id.clone())
                }),
            };
            self.active_llm_profile_id = resolved_active_id;
            self.llm_backend = self
                .active_llm_profile_id
                .as_deref()
                .and_then(|id| self.llm_profiles.iter().find(|p| p.id == id))
                .map(|p| p.backend.clone())
                .or_else(|| {
                    if self.active_llm_profile_id.is_none() {
                        ai_cfg.llm_backend.clone()
                    } else {
                        None
                    }
                });
        } else if let Some(ref legacy) = ai_cfg.llm_backend {
            let profile = synthesize_legacy_profile(legacy);
            let id = profile.id.clone();
            self.llm_profiles = vec![profile];
            self.active_llm_profile_id = Some(id);
            self.llm_backend = Some(legacy.clone());
        } else {
            self.llm_profiles.clear();
            self.active_llm_profile_id = None;
            self.llm_backend = None;
        }
    }

    /// Returns a cloned list of all saved LLM provider profiles.
    #[must_use]
    pub fn llm_profiles(&self) -> Vec<LlmProfile> {
        self.llm_profiles.clone()
    }

    /// Returns the currently active LLM profile ID, if any.
    #[must_use]
    pub fn active_llm_profile_id(&self) -> Option<String> {
        self.active_llm_profile_id.clone()
    }

    /// Returns a reference to the currently active LLM profile, if any.
    #[must_use]
    pub fn active_llm_profile(&self) -> Option<&LlmProfile> {
        let active_id = self.active_llm_profile_id.as_deref()?;
        self.llm_profiles.iter().find(|p| p.id == active_id)
    }

    /// Inserts or updates a saved LLM provider profile, optionally making it active.
    pub fn upsert_llm_profile(
        &mut self,
        workspace: &str,
        profile: LlmProfile,
        make_active: bool,
    ) -> Result<()> {
        let mut next_profiles = self.llm_profiles.clone();
        let mut normalized = normalize_profile(profile);

        if let Some(existing) = next_profiles.iter_mut().find(|p| p.id == normalized.id) {
            if normalized.models.is_empty()
                && existing.backend.backend_endpoint() == normalized.backend.backend_endpoint()
            {
                normalized.models = existing.models.clone();
                ensure_backend_model_in_list(&normalized.backend, &mut normalized.models);
            }
            *existing = normalized.clone();
        } else {
            next_profiles.push(normalized.clone());
        }

        let next_active_id = if make_active {
            Some(normalized.id)
        } else {
            self.active_llm_profile_id.clone()
        };

        self.persist_llm_profiles_state(workspace, next_profiles, next_active_id, true)
    }

    /// Deletes a saved LLM provider profile by ID.
    ///
    /// If the active profile is deleted, switches active to the first remaining profile or `None`.
    pub fn delete_llm_profile(&mut self, workspace: &str, profile_id: &str) -> Result<()> {
        let mut next_profiles = self.llm_profiles.clone();
        next_profiles.retain(|p| p.id != profile_id);

        let next_active_id = if self.active_llm_profile_id.as_deref() == Some(profile_id) {
            next_profiles.first().map(|p| p.id.clone())
        } else {
            self.active_llm_profile_id.clone()
        };

        self.persist_llm_profiles_state(workspace, next_profiles, next_active_id, true)?;

        if let Ok(mut guard) = self.agent_sessions.lock() {
            for rt in guard.values_mut() {
                if rt.state.profile_override_id.as_deref() == Some(profile_id) {
                    rt.state.profile_override_id = None;
                    rt.state.model_override = None;
                }
            }
        }
        Ok(())
    }

    /// Activates an existing saved LLM provider profile by ID.
    pub fn select_llm_profile(&mut self, workspace: &str, profile_id: &str) -> Result<()> {
        if !self.llm_profiles.iter().any(|p| p.id == profile_id) {
            return Err(anyhow!("unknown LLM profile: {profile_id}"));
        }
        let next_profiles = self.llm_profiles.clone();
        let next_active_id = Some(profile_id.to_string());
        self.persist_llm_profiles_state(workspace, next_profiles, next_active_id, true)
    }

    /// Updates `profile_id`'s active model, ensures `model` is in `profile.models`, activates that
    /// profile, and persists the updated configuration.
    pub fn switch_active_model(
        &mut self,
        workspace: &str,
        profile_id: &str,
        model: &str,
    ) -> Result<()> {
        let trimmed_model = model.trim();
        if trimmed_model.is_empty() {
            return Err(anyhow!("model name cannot be empty"));
        }

        let mut next_profiles = self.llm_profiles.clone();
        let profile = next_profiles
            .iter_mut()
            .find(|p| p.id == profile_id)
            .ok_or_else(|| anyhow!("unknown LLM profile: {profile_id}"))?;

        profile.backend = profile.backend.with_model(trimmed_model);
        if !profile.models.iter().any(|m| m == trimmed_model) {
            profile.models.push(trimmed_model.to_string());
        }

        let next_active_id = Some(profile_id.to_string());
        self.persist_llm_profiles_state(workspace, next_profiles, next_active_id, false)
    }

    /// Saves a fetched/pinned list of model names onto `profile_id` and persists it so the
    /// in-chat switcher always has them available.
    pub fn set_profile_models(
        &mut self,
        workspace: &str,
        profile_id: &str,
        models: Vec<String>,
    ) -> Result<()> {
        let mut next_profiles = self.llm_profiles.clone();
        let profile = next_profiles
            .iter_mut()
            .find(|p| p.id == profile_id)
            .ok_or_else(|| anyhow!("unknown LLM profile: {profile_id}"))?;

        profile.models = dedupe_models(models);
        ensure_backend_model_in_list(&profile.backend, &mut profile.models);

        let next_active_id = self.active_llm_profile_id.clone();
        self.persist_llm_profiles_state(workspace, next_profiles, next_active_id, false)
    }

    fn persist_llm_profiles_state(
        &mut self,
        workspace: &str,
        next_profiles: Vec<LlmProfile>,
        next_active_id: Option<String>,
        reset_probe_state: bool,
    ) -> Result<()> {
        let active_profile = next_active_id
            .as_deref()
            .and_then(|id| next_profiles.iter().find(|p| p.id == id));
        let next_backend = active_profile.map(|p| p.backend.clone());
        let next_models = active_profile.map(|p| p.models.clone());
        let backend_changed = self.llm_backend != next_backend;

        let mut config = AppConfig::load(Some(workspace.to_string()))?;
        config.ai.llm_profiles = next_profiles.clone();
        config.ai.active_llm_profile_id = next_active_id.clone();
        config.ai.llm_backend = next_backend.clone();
        config.save()?;

        self.llm_profiles = next_profiles;
        self.active_llm_profile_id = next_active_id;
        self.llm_backend = next_backend;

        if reset_probe_state || backend_changed {
            if let Ok(mut guard) = self.synthesis.lock() {
                if backend_changed {
                    guard.last_test = None;
                }
                if reset_probe_state {
                    guard.models_gen = guard.models_gen.wrapping_add(1);
                    guard.models_busy = false;
                    guard.models_error = None;
                    guard.available_models = next_models.unwrap_or_default();
                }
            }
        }

        self.bus.emit(CoreEvent::AiControlUpdated);
        Ok(())
    }

    /// Persists the workspace LLM synthesis backend (`None` = offline heuristics; BYOK stores
    /// strictly a `secret:<id>` sentinel or env var name, never raw API key material).
    pub fn set_llm_backend(&mut self, workspace: &str, backend: Option<LlmBackend>) -> Result<()> {
        match backend {
            None => {
                let mut config = AppConfig::load(Some(workspace.to_string()))?;
                config.ai.llm_profiles = self.llm_profiles.clone();
                config.ai.active_llm_profile_id = None;
                config.ai.llm_backend = None;
                config.save()?;
                self.active_llm_profile_id = None;
                self.llm_backend = None;
                if let Ok(mut guard) = self.synthesis.lock() {
                    guard.last_test = None;
                    guard.models_gen = guard.models_gen.wrapping_add(1);
                    guard.models_busy = false;
                    guard.available_models.clear();
                    guard.models_error = None;
                }
                self.bus.emit(CoreEvent::AiControlUpdated);
                Ok(())
            }
            Some(b) => {
                let profile = synthesize_legacy_profile(&b);
                self.upsert_llm_profile(workspace, profile, true)
            }
        }
    }
}

pub(in crate::ai_control) fn format_profile_label(
    profile: &LlmProfile,
    model_override: Option<&str>,
) -> String {
    let label = profile.label.trim();
    let effective_model = model_override
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .or_else(|| profile.backend.backend_model());
    if label.is_empty() {
        return match effective_model {
            Some(m) => backend_display_label(&profile.backend.with_model(m)),
            None => backend_display_label(&profile.backend),
        };
    }
    match effective_model {
        Some(model) => format!("{label} · {model}"),
        None => label.to_string(),
    }
}

fn legacy_profile_label(backend: &LlmBackend) -> String {
    match backend {
        LlmBackend::LocalMcp { .. } => "Local MCP".to_string(),
        LlmBackend::Ollama { .. } => LlmProviderPreset::Ollama.label().to_string(),
        LlmBackend::Anthropic { .. } => LlmProviderPreset::Anthropic.label().to_string(),
        LlmBackend::OpenAiCompatible { endpoint, .. } => {
            let lower = endpoint.to_ascii_lowercase();
            if lower.contains("openai.azure.com") {
                "Azure OpenAI".to_string()
            } else {
                LlmProviderPreset::infer_from_endpoint(endpoint, false)
                    .label()
                    .to_string()
            }
        }
    }
}

fn synthesize_legacy_profile(backend: &LlmBackend) -> LlmProfile {
    let label = legacy_profile_label(backend);
    let endpoint = backend.backend_endpoint().unwrap_or("");
    let id = make_profile_id(&label, endpoint);
    let mut models = Vec::new();
    ensure_backend_model_in_list(backend, &mut models);
    LlmProfile {
        id,
        label,
        backend: backend.clone(),
        models,
    }
}

fn normalize_profile(mut profile: LlmProfile) -> LlmProfile {
    profile.label = profile.label.trim().to_string();
    if profile.label.is_empty() {
        profile.label = legacy_profile_label(&profile.backend);
    }
    profile.id = profile.id.trim().to_string();
    if profile.id.is_empty() {
        let endpoint = profile.backend.backend_endpoint().unwrap_or("");
        profile.id = make_profile_id(&profile.label, endpoint);
    }
    profile.models = dedupe_models(profile.models);
    ensure_backend_model_in_list(&profile.backend, &mut profile.models);
    profile
}

fn dedupe_models(models: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for model in models {
        let trimmed = model.trim();
        if !trimmed.is_empty() && !out.iter().any(|existing| existing == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    out
}

fn ensure_backend_model_in_list(backend: &LlmBackend, models: &mut Vec<String>) {
    if let Some(model) = backend.backend_model()
        && !models.iter().any(|existing| existing == model)
    {
        models.push(model.to_string());
    }
}
