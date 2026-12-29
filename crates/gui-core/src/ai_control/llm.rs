//! Local-first, BYOK, and offline-heuristic LLM synthesis & command diagnosis bridge.

use std::sync::Arc;
use std::thread;

use anyhow::{Result, anyhow};
use bayesian_ssh::config::{AiConfig, AppConfig};
use bayesian_ssh::services::ai::synthesis::{
    ApiKeyStatus, CommandSynthRequest, ErrorDiagnosisRequest, LlmBackend, LlmProfile,
    LlmProviderPreset, LlmSecretStore, backend_display_label, diagnose_command_error,
    diagnose_offline_heuristics, inspect_api_key_spec, list_llm_models, make_profile_id,
    provider_secret_id, resolve_api_key_spec, strip_secret_ref, synthesize_command_offline,
    synthesize_shell_command, test_llm_backend,
};
use bayesian_ssh::services::inventory::secrets::SECRET_SENTINEL_PREFIX;
use zeroize::Zeroizing;

use super::{AiControlPlane, AiSynthesisState, run_control_io_value};
use crate::events::{CoreEvent, ToastLevel};

impl AiControlPlane {
    /// Returns a snapshot of async LLM synthesis / diagnosis / connectivity test state.
    pub fn synthesis_state(&self) -> AiSynthesisState {
        self.synthesis
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|p| p.into_inner().clone())
    }

    /// Clears the stored latest error diagnosis card and invalidates any in-flight request.
    pub fn clear_diagnosis(&self) {
        if let Ok(mut guard) = self.synthesis.lock() {
            guard.diagnosis_gen = guard.diagnosis_gen.wrapping_add(1);
            guard.latest_diagnosis = None;
            guard.diagnosis_busy = false;
        }
    }

    /// Cancels any in-flight command synthesis request so stale results are ignored.
    pub fn cancel_synthesis(&self) {
        if let Ok(mut guard) = self.synthesis.lock() {
            guard.synth_gen = guard.synth_gen.wrapping_add(1);
            guard.synth_busy = false;
        }
        self.bus.emit(CoreEvent::AiControlUpdated);
    }

    /// Cancels any in-flight model-list fetch so stale responses are ignored.
    pub fn cancel_models(&self) {
        if let Ok(mut guard) = self.synthesis.lock() {
            guard.models_gen = guard.models_gen.wrapping_add(1);
            guard.models_busy = false;
        }
        self.bus.emit(CoreEvent::AiControlUpdated);
    }

    /// Reloads saved multi-provider LLM profiles from the workspace `config.json`.
    pub(super) fn refresh_llm_profiles(&mut self, workspace: &str) {
        if let Ok(config) = AppConfig::load(Some(workspace.to_string())) {
            self.load_llm_profiles_from_ai_config(&config.ai);
        }
    }

    /// Populates `llm_profiles`, `active_llm_profile_id`, and `llm_backend` from `AiConfig`.
    ///
    /// If `ai_cfg.llm_profiles` is empty and a legacy single `ai_cfg.llm_backend` is configured,
    /// synthesizes one in-memory [`LlmProfile`] and marks it active.
    pub(super) fn load_llm_profiles_from_ai_config(&mut self, ai_cfg: &AiConfig) {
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

    /// Returns a concise human-readable label for the configured LLM provider.
    pub fn llm_backend_label(&self) -> String {
        if let Some(profile) = self.active_llm_profile() {
            return format_profile_label(profile, None);
        }
        match &self.llm_backend {
            None => "Offline Heuristics".to_string(),
            Some(backend) => backend_display_label(backend),
        }
    }

    /// Resolves the BYOK API key for `backend` solely for in-memory pre-dispatch redaction.
    pub(super) fn resolve_api_key_for_backend(
        &self,
        backend: Option<&LlmBackend>,
    ) -> Option<Zeroizing<String>> {
        let store = LlmSecretStore::new();
        match backend {
            Some(LlmBackend::OpenAiCompatible { api_key_env, .. }) => {
                resolve_api_key_spec(api_key_env, &store, true)
                    .ok()
                    .flatten()
            }
            Some(LlmBackend::Anthropic { api_key_env, .. }) => {
                resolve_api_key_spec(api_key_env, &store, false)
                    .ok()
                    .flatten()
            }
            _ => None,
        }
    }

    /// Resolves the active BYOK API key solely for in-memory pre-dispatch redaction.
    #[allow(dead_code)]
    pub(super) fn resolve_active_api_key(&self) -> Option<Zeroizing<String>> {
        self.resolve_api_key_for_backend(self.llm_backend.as_ref())
    }

    /// Inspects the configured BYOK API key status (OS keyring, vault file, or env var).
    pub fn llm_api_key_status(&self) -> Option<ApiKeyStatus> {
        let store = LlmSecretStore::new();
        match &self.llm_backend {
            Some(LlmBackend::OpenAiCompatible { api_key_env, .. }) => {
                Some(inspect_api_key_spec(api_key_env, &store, true))
            }
            Some(LlmBackend::Anthropic { api_key_env, .. }) => {
                Some(inspect_api_key_spec(api_key_env, &store, false))
            }
            _ => None,
        }
    }

    /// Checks whether the configured BYOK API key is ready (without reading its value).
    pub fn llm_env_var_status(&self) -> Option<(String, bool)> {
        let status = self.llm_api_key_status()?;
        Some((status.badge_label(), status.is_ready()))
    }

    /// Stores a BYOK API key securely in OS keyring / encrypted vault and returns its sentinel.
    pub fn store_llm_api_key(
        &self,
        provider_slug: &str,
        endpoint: &str,
        raw_api_key: &str,
    ) -> Result<String> {
        let id = provider_secret_id(provider_slug, endpoint);
        let store = LlmSecretStore::new();
        store.set(&id, raw_api_key)?;
        Ok(format!("{SECRET_SENTINEL_PREFIX}{id}"))
    }

    /// Deletes a stored BYOK API key referenced by `secret:<id>`.
    pub fn clear_llm_api_key(&self, spec: &str) -> Result<()> {
        if let Some(id) = strip_secret_ref(spec) {
            let store = LlmSecretStore::new();
            store.delete(id)?;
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

    /// Fetches available models asynchronously from an Ollama or OpenAI-compatible backend.
    pub fn fetch_llm_models_async(&self, backend: LlmBackend) {
        let synth = Arc::clone(&self.synthesis);
        let bus = self.bus.clone();
        let my_gen = if let Ok(mut guard) = synth.lock() {
            guard.models_gen = guard.models_gen.wrapping_add(1);
            guard.models_busy = true;
            guard.models_error = None;
            guard.models_gen
        } else {
            return;
        };
        bus.emit(CoreEvent::AiControlUpdated);

        let _ = thread::Builder::new()
            .name("bssh-ai-models".to_string())
            .spawn(move || {
                let res = run_control_io_value(async move { list_llm_models(&backend).await });
                match res {
                    Ok(models) => {
                        let count = models.len();
                        let applied = if let Ok(mut guard) = synth.lock() {
                            if guard.models_gen != my_gen {
                                false
                            } else {
                                guard.models_busy = false;
                                guard.available_models = models;
                                guard.models_error = None;
                                true
                            }
                        } else {
                            false
                        };
                        if applied {
                            bus.emit(CoreEvent::Toast {
                                level: ToastLevel::Info,
                                message: if count == 0 {
                                    "Provider does not expose a model list endpoint".to_string()
                                } else {
                                    format!("Loaded {count} model(s) from provider")
                                },
                            });
                            bus.emit(CoreEvent::AiControlUpdated);
                        }
                    }
                    Err(err) => {
                        let applied = if let Ok(mut guard) = synth.lock() {
                            if guard.models_gen != my_gen {
                                false
                            } else {
                                guard.models_busy = false;
                                guard.models_error = Some(err.to_string());
                                true
                            }
                        } else {
                            false
                        };
                        if applied {
                            bus.emit(CoreEvent::Toast {
                                level: ToastLevel::Warning,
                                message: format!("Could not list models: {err}"),
                            });
                            bus.emit(CoreEvent::AiControlUpdated);
                        }
                    }
                }
            });
    }

    /// Runs a non-blocking connectivity test against the configured `LlmBackend`.
    pub fn test_llm_connection_async(&self) {
        let Some(backend) = self.llm_backend.clone() else {
            if let Ok(mut guard) = self.synthesis.lock() {
                guard.test_busy = false;
                guard.last_test = Some((true, "Offline heuristics active (zero network)".into()));
            }
            self.bus.emit(CoreEvent::Toast {
                level: ToastLevel::Info,
                message: "Offline heuristics mode requires no external connection".to_string(),
            });
            self.bus.emit(CoreEvent::AiControlUpdated);
            return;
        };

        let synth = Arc::clone(&self.synthesis);
        let bus = self.bus.clone();
        if let Ok(mut guard) = synth.lock() {
            guard.test_busy = true;
            guard.last_test = None;
        }
        bus.emit(CoreEvent::AiControlUpdated);

        let _ = thread::Builder::new()
            .name("bssh-ai-llm-test".to_string())
            .spawn(move || {
                let res = run_control_io_value(async move { test_llm_backend(&backend).await });
                let (ok, msg) = match res {
                    Ok(reply) => (true, format!("Connected ({reply})")),
                    Err(err) => (false, format!("{err}")),
                };
                if let Ok(mut guard) = synth.lock() {
                    guard.test_busy = false;
                    guard.last_test = Some((ok, msg.clone()));
                }
                bus.emit(CoreEvent::Toast {
                    level: if ok {
                        ToastLevel::Success
                    } else {
                        ToastLevel::Error
                    },
                    message: format!("AI Provider test: {msg}"),
                });
                bus.emit(CoreEvent::AiControlUpdated);
            });
    }

    /// Diagnoses a failed terminal command asynchronously using the configured LLM provider
    /// (with pre-dispatch secret redaction, cancellation on dismiss, and offline fallback).
    pub fn diagnose_error_async(&self, req: ErrorDiagnosisRequest) {
        let instant = diagnose_offline_heuristics(&req, &[]);
        let Some(backend) = self.llm_backend.clone() else {
            if let Ok(mut guard) = self.synthesis.lock() {
                guard.diagnosis_gen = guard.diagnosis_gen.wrapping_add(1);
                guard.diagnosis_busy = false;
                guard.latest_diagnosis = Some(instant.clone());
            }
            self.bus.emit(CoreEvent::Toast {
                level: ToastLevel::Info,
                message: format!(
                    "Diagnosis: {} ({} secrets redacted)",
                    instant.root_cause, instant.redactions_applied
                ),
            });
            self.bus.emit(CoreEvent::AiControlUpdated);
            return;
        };

        let synth = Arc::clone(&self.synthesis);
        let bus = self.bus.clone();
        let label = self.llm_backend_label();
        let my_gen = if let Ok(mut guard) = synth.lock() {
            guard.diagnosis_gen = guard.diagnosis_gen.wrapping_add(1);
            guard.diagnosis_busy = true;
            guard.latest_diagnosis = Some(instant.clone());
            guard.diagnosis_gen
        } else {
            return;
        };
        bus.emit(CoreEvent::Toast {
            level: ToastLevel::Info,
            message: format!("Analyzing error with {label}…"),
        });
        bus.emit(CoreEvent::AiControlUpdated);

        let _ = thread::Builder::new()
            .name("bssh-ai-diagnose".to_string())
            .spawn(move || {
                let res = run_control_io_value(async move {
                    diagnose_command_error(Some(&backend), &req, &[]).await
                });
                match res {
                    Ok(diag) => {
                        let used_llm = diag.used_llm;
                        let toast_msg = if used_llm {
                            format!(
                                "AI Diagnosis: {} ({} secrets redacted)",
                                diag.root_cause, diag.redactions_applied
                            )
                        } else {
                            format!(
                                "LLM returned non-JSON; showing offline diagnosis ({})",
                                diag.root_cause
                            )
                        };
                        let applied = if let Ok(mut guard) = synth.lock() {
                            if guard.diagnosis_gen != my_gen {
                                false
                            } else {
                                guard.diagnosis_busy = false;
                                guard.latest_diagnosis = Some(diag);
                                true
                            }
                        } else {
                            false
                        };
                        if applied {
                            bus.emit(CoreEvent::Toast {
                                level: if used_llm {
                                    ToastLevel::Success
                                } else {
                                    ToastLevel::Warning
                                },
                                message: toast_msg,
                            });
                            bus.emit(CoreEvent::AiControlUpdated);
                        }
                    }
                    Err(err) => {
                        let applied = if let Ok(mut guard) = synth.lock() {
                            if guard.diagnosis_gen != my_gen {
                                false
                            } else {
                                guard.diagnosis_busy = false;
                                guard.latest_diagnosis = Some(instant);
                                true
                            }
                        } else {
                            false
                        };
                        if applied {
                            bus.emit(CoreEvent::Toast {
                                level: ToastLevel::Warning,
                                message: format!(
                                    "LLM unavailable ({err}); showing offline diagnosis"
                                ),
                            });
                            bus.emit(CoreEvent::AiControlUpdated);
                        }
                    }
                }
            });
    }

    /// Synthesizes a shell command from natural language asynchronously (falls back cleanly
    /// to offline heuristics if no provider is configured or the provider is unreachable).
    pub fn synthesize_command_async(&self, req: CommandSynthRequest) {
        if req.intent.trim().is_empty() {
            return;
        }
        let Some(backend) = self.llm_backend.clone() else {
            let res = synthesize_command_offline(&req, &[]);
            if let Ok(mut guard) = self.synthesis.lock() {
                guard.synth_busy = false;
                guard.latest_synth = Some(res);
                guard.synth_revision = guard.synth_revision.wrapping_add(1);
            }
            self.bus.emit(CoreEvent::AiControlUpdated);
            return;
        };

        let synth = Arc::clone(&self.synthesis);
        let bus = self.bus.clone();
        let my_gen = if let Ok(mut guard) = synth.lock() {
            guard.synth_gen = guard.synth_gen.wrapping_add(1);
            guard.synth_busy = true;
            guard.synth_gen
        } else {
            return;
        };
        bus.emit(CoreEvent::AiControlUpdated);

        let _ = thread::Builder::new()
            .name("bssh-ai-synth".to_string())
            .spawn(move || {
                let fallback_req = req.clone();
                let res = run_control_io_value(async move {
                    synthesize_shell_command(Some(&backend), &req, &[]).await
                });
                match res {
                    Ok(out) => {
                        let used_llm = out.used_llm;
                        let applied = if let Ok(mut guard) = synth.lock() {
                            if guard.synth_gen != my_gen {
                                false
                            } else {
                                guard.synth_busy = false;
                                guard.latest_synth = Some(out);
                                guard.synth_revision = guard.synth_revision.wrapping_add(1);
                                true
                            }
                        } else {
                            false
                        };
                        if applied {
                            bus.emit(CoreEvent::Toast {
                                level: if used_llm {
                                    ToastLevel::Success
                                } else {
                                    ToastLevel::Warning
                                },
                                message: if used_llm {
                                    "Synthesized command loaded into AST Sandbox".to_string()
                                } else {
                                    "LLM returned unparseable output; loaded offline fallback"
                                        .to_string()
                                },
                            });
                            bus.emit(CoreEvent::AiControlUpdated);
                        }
                    }
                    Err(err) => {
                        let fallback = synthesize_command_offline(&fallback_req, &[]);
                        let applied = if let Ok(mut guard) = synth.lock() {
                            if guard.synth_gen != my_gen {
                                false
                            } else {
                                guard.synth_busy = false;
                                guard.latest_synth = Some(fallback);
                                guard.synth_revision = guard.synth_revision.wrapping_add(1);
                                true
                            }
                        } else {
                            false
                        };
                        if applied {
                            bus.emit(CoreEvent::Toast {
                                level: ToastLevel::Warning,
                                message: format!("LLM unavailable ({err}); used offline synthesis"),
                            });
                            bus.emit(CoreEvent::AiControlUpdated);
                        }
                    }
                }
            });
    }
}

pub(super) fn format_profile_label(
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

#[cfg(test)]
mod llm_profile_tests {
    use super::*;
    use uuid::Uuid;

    struct TempWorkspace {
        name: String,
    }

    impl TempWorkspace {
        fn new(prefix: &str) -> Self {
            Self {
                name: format!("{prefix}-{}", Uuid::new_v4().simple()),
            }
        }
    }

    impl Drop for TempWorkspace {
        fn drop(&mut self) {
            if let Some(dir) = dirs::config_dir() {
                let env_dir = dir
                    .join("bayesian-ssh")
                    .join("environments")
                    .join(&self.name);
                let _ = std::fs::remove_dir_all(env_dir);
            }
        }
    }

    #[test]
    fn legacy_single_backend_migrates_to_in_memory_profile() {
        let mut plane = AiControlPlane::inert();
        let legacy = LlmBackend::OpenAiCompatible {
            endpoint: "http://127.0.0.1:1234/v1".to_string(),
            model: "qwen2.5-coder-7b".to_string(),
            api_key_env: String::new(),
        };
        let ai_cfg = AiConfig {
            llm_backend: Some(legacy.clone()),
            llm_profiles: Vec::new(),
            active_llm_profile_id: None,
            ..Default::default()
        };

        plane.load_llm_profiles_from_ai_config(&ai_cfg);

        assert_eq!(plane.llm_profiles.len(), 1);
        let profile = &plane.llm_profiles[0];
        assert_eq!(
            profile.id,
            make_profile_id("LM Studio", "http://127.0.0.1:1234/v1")
        );
        assert_eq!(profile.label, "LM Studio");
        assert_eq!(profile.backend, legacy);
        assert_eq!(profile.models, vec!["qwen2.5-coder-7b".to_string()]);
        assert_eq!(
            plane.active_llm_profile_id.as_deref(),
            Some(profile.id.as_str())
        );
        assert_eq!(plane.llm_backend, Some(legacy));
        assert_eq!(plane.llm_backend_label(), "LM Studio · qwen2.5-coder-7b");
    }

    #[test]
    fn upsert_select_delete_and_switch_active_model_persist_and_mirror_backend() {
        let ws = TempWorkspace::new("test-llm-crud");
        let mut plane = AiControlPlane::inert();

        let ollama_backend = LlmBackend::Ollama {
            endpoint: "http://127.0.0.1:11434".to_string(),
            model: "llama3.2".to_string(),
        };
        let ollama = LlmProfile {
            id: make_profile_id("Local Ollama", "http://127.0.0.1:11434"),
            label: "Local Ollama".to_string(),
            backend: ollama_backend.clone(),
            models: vec!["llama3.2".to_string()],
        };
        let openrouter_backend = LlmBackend::OpenAiCompatible {
            endpoint: "https://openrouter.ai/api/v1".to_string(),
            model: "anthropic/claude-sonnet-4".to_string(),
            api_key_env: "OPENROUTER_API_KEY".to_string(),
        };
        let openrouter = LlmProfile {
            id: make_profile_id("OpenRouter", "https://openrouter.ai/api/v1"),
            label: "OpenRouter".to_string(),
            backend: openrouter_backend.clone(),
            models: vec!["anthropic/claude-sonnet-4".to_string()],
        };

        // 1. Upsert first profile as active.
        plane
            .upsert_llm_profile(&ws.name, ollama.clone(), true)
            .expect("upsert ollama");
        assert_eq!(plane.llm_profiles().len(), 1);
        assert_eq!(
            plane.active_llm_profile_id().as_deref(),
            Some(ollama.id.as_str())
        );
        assert_eq!(plane.llm_backend, Some(ollama_backend.clone()));
        assert_eq!(plane.llm_backend_label(), "Local Ollama · llama3.2");

        // 2. Upsert second profile without making it active.
        plane
            .upsert_llm_profile(&ws.name, openrouter.clone(), false)
            .expect("upsert openrouter");
        assert_eq!(plane.llm_profiles().len(), 2);
        assert_eq!(
            plane.active_llm_profile_id().as_deref(),
            Some(ollama.id.as_str())
        );

        // 3. Save fetched models onto second profile and verify persistence.
        plane
            .set_profile_models(
                &ws.name,
                &openrouter.id,
                vec![
                    "openai/gpt-4o".to_string(),
                    "openai/gpt-4o".to_string(),
                    " ".to_string(),
                ],
            )
            .expect("set profile models");
        let saved_or = plane
            .llm_profiles()
            .into_iter()
            .find(|p| p.id == openrouter.id)
            .unwrap();
        assert_eq!(
            saved_or.models,
            vec![
                "openai/gpt-4o".to_string(),
                "anthropic/claude-sonnet-4".to_string()
            ]
        );

        // 4. Select second profile.
        plane
            .select_llm_profile(&ws.name, &openrouter.id)
            .expect("select openrouter");
        assert_eq!(
            plane.active_llm_profile_id().as_deref(),
            Some(openrouter.id.as_str())
        );
        assert_eq!(plane.llm_backend, Some(openrouter_backend));
        assert_eq!(
            plane.llm_backend_label(),
            "OpenRouter · anthropic/claude-sonnet-4"
        );

        // 5. Switch active model on Ollama profile -> updates model, adds to models list, activates it.
        plane
            .switch_active_model(&ws.name, &ollama.id, "qwen3:8b")
            .expect("switch active model");
        assert_eq!(
            plane.active_llm_profile_id().as_deref(),
            Some(ollama.id.as_str())
        );
        assert_eq!(
            plane.llm_backend.as_ref().and_then(LlmBackend::backend_model),
            Some("qwen3:8b")
        );
        assert_eq!(plane.llm_backend_label(), "Local Ollama · qwen3:8b");
        let updated_ollama = plane
            .llm_profiles()
            .into_iter()
            .find(|p| p.id == ollama.id)
            .unwrap();
        assert!(updated_ollama.models.contains(&"qwen3:8b".to_string()));
        assert!(updated_ollama.models.contains(&"llama3.2".to_string()));

        // Verify disk config mirrored llm_profiles, active_llm_profile_id, and llm_backend.
        let reloaded_cfg = AppConfig::load(Some(ws.name.clone())).expect("load config");
        assert_eq!(reloaded_cfg.ai.llm_profiles.len(), 2);
        assert_eq!(
            reloaded_cfg.ai.active_llm_profile_id.as_deref(),
            Some(ollama.id.as_str())
        );
        assert_eq!(
            reloaded_cfg
                .ai
                .llm_backend
                .as_ref()
                .and_then(LlmBackend::backend_model),
            Some("qwen3:8b")
        );

        // 6. Delete active profile -> falls back to first remaining profile (openrouter).
        plane
            .delete_llm_profile(&ws.name, &ollama.id)
            .expect("delete active ollama");
        assert_eq!(plane.llm_profiles().len(), 1);
        assert_eq!(
            plane.active_llm_profile_id().as_deref(),
            Some(openrouter.id.as_str())
        );
        assert_eq!(
            plane.llm_backend_label(),
            "OpenRouter · anthropic/claude-sonnet-4"
        );

        // 7. Delete last remaining profile -> active becomes None (offline).
        plane
            .delete_llm_profile(&ws.name, &openrouter.id)
            .expect("delete last profile");
        assert!(plane.llm_profiles().is_empty());
        assert_eq!(plane.active_llm_profile_id(), None);
        assert_eq!(plane.llm_backend, None);
        assert_eq!(plane.llm_backend_label(), "Offline Heuristics");
    }
}
