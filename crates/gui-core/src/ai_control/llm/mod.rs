//! Local-first, BYOK, and offline-heuristic LLM synthesis & command diagnosis bridge.

mod profiles;
mod tasks;
#[cfg(test)]
mod tests;

pub(super) use profiles::format_profile_label;

use std::sync::atomic::Ordering;

use anyhow::Result;
use bayesian_ssh::services::ai::synthesis::{
    ApiKeyStatus, LlmBackend, LlmSecretStore, backend_display_label, inspect_api_key_spec,
    provider_secret_id, resolve_api_key_spec, strip_secret_ref,
};
use bayesian_ssh::services::inventory::secrets::SECRET_SENTINEL_PREFIX;
use zeroize::Zeroizing;

use super::{AiControlPlane, AiSynthesisState};
use crate::events::CoreEvent;

impl AiControlPlane {
    /// Lock-free monotonic revision counter bumped on every `AiSynthesisState` mutation.
    pub fn synthesis_revision(&self) -> u64 {
        self.synthesis_rev.load(Ordering::Acquire)
    }

    pub(super) fn bump_synthesis_revision(&self) {
        self.synthesis_rev.fetch_add(1, Ordering::Release);
    }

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
            self.bump_synthesis_revision();
        }
    }

    /// Cancels any in-flight command synthesis request so stale results are ignored.
    pub fn cancel_synthesis(&self) {
        if let Ok(mut guard) = self.synthesis.lock() {
            guard.synth_gen = guard.synth_gen.wrapping_add(1);
            guard.synth_busy = false;
            self.bump_synthesis_revision();
        }
        self.bus.emit(CoreEvent::AiControlUpdated);
    }

    /// Cancels any in-flight model-list fetch so stale responses are ignored.
    pub fn cancel_models(&self) {
        if let Ok(mut guard) = self.synthesis.lock() {
            guard.models_gen = guard.models_gen.wrapping_add(1);
            guard.models_busy = false;
            self.bump_synthesis_revision();
        }
        self.bus.emit(CoreEvent::AiControlUpdated);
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
}
