//! Per-session assistant state accessors, model overrides, cancellation, human priority, and export.

use std::sync::atomic::Ordering;

use bayesian_ssh::services::ai::policy as ai_policy;
use bayesian_ssh::services::ai::synthesis::{LlmBackend, backend_display_label};
use bayesian_ssh::services::ai::types::{Policy, Profile};
use uuid::Uuid;

use super::helpers::finalize_streaming_entries;
use super::markdown::format_thread_markdown;
use super::types::{
    AgentEntry, AgentEntryKind, AgentTarget, CommandStepStatus, ResponseVerbosity,
    SessionAgentRuntime, SessionAgentState,
};
use crate::ai_control::AiControlPlane;
use crate::ai_control::llm::format_profile_label;
use crate::events::CoreEvent;

impl AiControlPlane {
    /// Returns a cloned snapshot of `session_id`'s isolated assistant state.
    pub fn agent_session_state(&self, session_id: Uuid) -> SessionAgentState {
        let guard = self
            .agent_sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        guard
            .get(&session_id)
            .map(|rt| rt.state.clone())
            .unwrap_or_else(|| SessionAgentState::new(session_id))
    }

    /// Sets the command execution target (`CurrentSession` or `DedicatedAgentSession`) for `session_id`.
    pub fn set_agent_target(&self, session_id: Uuid, target: AgentTarget) {
        if let Ok(mut guard) = self.agent_sessions.lock() {
            let rt = guard
                .entry(session_id)
                .or_insert_with(|| SessionAgentRuntime::new(session_id));
            rt.state.target = target;
        }
        self.bus.emit(CoreEvent::AiControlUpdated);
    }

    /// Sets the assistant response verbosity (`Concise` or `Detailed`) for `session_id`.
    pub fn set_agent_verbosity(&self, session_id: Uuid, verbosity: ResponseVerbosity) {
        if let Ok(mut guard) = self.agent_sessions.lock() {
            let rt = guard
                .entry(session_id)
                .or_insert_with(|| SessionAgentRuntime::new(session_id));
            rt.state.verbosity = verbosity;
        }
        self.bus.emit(CoreEvent::AiControlUpdated);
    }

    /// Updates the editable command draft on the session's pending approval card.
    pub fn set_pending_editable_command(&self, session_id: Uuid, edited: String) {
        if let Ok(mut guard) = self.agent_sessions.lock()
            && let Some(rt) = guard.get_mut(&session_id)
            && let Some(pending) = rt.state.pending_approval.as_mut()
        {
            pending.editable_command = edited;
        }
    }

    /// Sets or clears a per-session provider profile and/or model override.
    pub fn set_session_model_override(
        &self,
        session_id: Uuid,
        profile_id: Option<String>,
        model: Option<String>,
    ) {
        let clean_profile = profile_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let clean_model = model
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Ok(mut guard) = self.agent_sessions.lock() {
            let rt = guard
                .entry(session_id)
                .or_insert_with(|| SessionAgentRuntime::new(session_id));
            rt.state.profile_override_id = clean_profile;
            rt.state.model_override = clean_model;
        }
        self.bus.emit(CoreEvent::AiControlUpdated);
    }

    /// Resolves the effective [`LlmBackend`] for `session_id`:
    /// session override -> active global profile -> legacy `self.llm_backend`.
    #[must_use]
    pub fn effective_backend_for_session(&self, session_id: Uuid) -> Option<LlmBackend> {
        let (profile_override_id, model_override) = self
            .agent_sessions
            .lock()
            .ok()
            .and_then(|guard| {
                guard.get(&session_id).map(|rt| {
                    (
                        rt.state.profile_override_id.clone(),
                        rt.state.model_override.clone(),
                    )
                })
            })
            .unwrap_or((None, None));

        if profile_override_id.as_deref() == Some("offline") {
            return None;
        }

        let base = profile_override_id
            .as_deref()
            .and_then(|id| self.llm_profiles.iter().find(|p| p.id == id))
            .map(|p| p.backend.clone())
            .or_else(|| self.active_llm_profile().map(|p| p.backend.clone()))
            .or_else(|| self.llm_backend.clone());

        match (base, model_override.as_deref()) {
            (Some(backend), Some(model)) if !model.trim().is_empty() => {
                Some(backend.with_model(model))
            }
            (backend, _) => backend,
        }
    }

    /// Returns a concise human-readable label for the effective provider/model of `session_id`.
    #[must_use]
    pub fn effective_label_for_session(&self, session_id: Uuid) -> String {
        let (profile_override_id, model_override) = self
            .agent_sessions
            .lock()
            .ok()
            .and_then(|guard| {
                guard.get(&session_id).map(|rt| {
                    (
                        rt.state.profile_override_id.clone(),
                        rt.state.model_override.clone(),
                    )
                })
            })
            .unwrap_or((None, None));

        if profile_override_id.as_deref() == Some("offline") {
            return "Offline Heuristics".to_string();
        }

        let effective_profile = profile_override_id
            .as_deref()
            .and_then(|id| self.llm_profiles.iter().find(|p| p.id == id))
            .or_else(|| self.active_llm_profile());

        if let Some(profile) = effective_profile {
            return format_profile_label(profile, model_override.as_deref());
        }

        match &self.llm_backend {
            None => "Offline Heuristics".to_string(),
            Some(backend) => match model_override.as_deref() {
                Some(model) if !model.trim().is_empty() => {
                    backend_display_label(&backend.with_model(model))
                }
                _ => backend_display_label(backend),
            },
        }
    }

    /// Clears `session_id`'s assistant thread and cancels any active turn (preserves target,
    /// verbosity, and per-session model overrides).
    pub fn clear_agent_session(&self, session_id: Uuid) {
        if let Ok(mut guard) = self.agent_sessions.lock()
            && let Some(rt) = guard.get_mut(&session_id)
        {
            rt.cancel_flag.store(true, Ordering::SeqCst);
            rt.turn_gen = rt.turn_gen.wrapping_add(1);
            rt.pending_step_entry_id = None;
            let target = rt.state.target;
            let verbosity = rt.state.verbosity;
            let profile_override_id = rt.state.profile_override_id.clone();
            let model_override = rt.state.model_override.clone();
            rt.state = SessionAgentState::new(session_id);
            rt.state.target = target;
            rt.state.verbosity = verbosity;
            rt.state.profile_override_id = profile_override_id;
            rt.state.model_override = model_override;
        }
        self.bus.emit(CoreEvent::AiControlUpdated);
    }

    /// Removes `session_id`'s assistant state completely (e.g. when a terminal tab is closed).
    pub fn remove_agent_session(&self, session_id: Uuid) {
        if let Ok(mut guard) = self.agent_sessions.lock()
            && let Some(rt) = guard.remove(&session_id)
        {
            rt.cancel_flag.store(true, Ordering::SeqCst);
        }
    }

    /// Immediately cancels any in-flight assistant streaming or command execution for `session_id`.
    pub fn stop_agent_turn(&self, session_id: Uuid) {
        let mut changed = false;
        if let Ok(mut guard) = self.agent_sessions.lock()
            && let Some(rt) = guard.get_mut(&session_id)
        {
            rt.cancel_flag.store(true, Ordering::SeqCst);
            rt.turn_gen = rt.turn_gen.wrapping_add(1);
            if rt.state.busy {
                rt.state.busy = false;
                finalize_streaming_entries(&mut rt.state.entries, CommandStepStatus::Cancelled);
                rt.state
                    .entries
                    .push(AgentEntry::new(AgentEntryKind::Notice {
                        text: "Stopped by operator".to_string(),
                        is_warning: false,
                    }));
                changed = true;
            }
        }
        if changed {
            self.bus.emit(CoreEvent::AiControlUpdated);
        }
    }

    /// Human-priority pause: when the operator types into a terminal while the assistant is
    /// actively executing a command step in that exact PTY, pauses automated execution cleanly.
    /// Does NOT interrupt the assistant while it is merely thinking, streaming text, or waiting
    /// for approval — so the user can always interact freely with their shell in parallel.
    pub fn notify_human_keystroke(&self, typed_session_id: Uuid) -> bool {
        let mut paused_any = false;
        if let Ok(mut guard) = self.agent_sessions.lock() {
            for rt in guard.values_mut() {
                if !rt.state.busy {
                    continue;
                }
                let running_pty_cmd = rt.state.entries.iter().any(|e| {
                    matches!(
                        &e.kind,
                        AgentEntryKind::CommandStep {
                            status: CommandStepStatus::Running,
                            ..
                        }
                    )
                });
                if !running_pty_cmd {
                    continue;
                }
                let targets_typed = match rt.state.target {
                    AgentTarget::CurrentSession => rt.state.session_id == typed_session_id,
                    AgentTarget::DedicatedAgentSession(Some(dedicated)) => {
                        dedicated == typed_session_id
                    }
                    AgentTarget::DedicatedAgentSession(None) => {
                        rt.state.session_id == typed_session_id
                    }
                };
                if targets_typed {
                    rt.cancel_flag.store(true, Ordering::SeqCst);
                    rt.turn_gen = rt.turn_gen.wrapping_add(1);
                    rt.state.busy = false;
                    rt.state.paused_by_human = true;
                    finalize_streaming_entries(&mut rt.state.entries, CommandStepStatus::Paused);
                    rt.state
                        .entries
                        .push(AgentEntry::new(AgentEntryKind::Notice {
                            text: "Automated command paused because you typed in this terminal — use \"Session agent\" to run in parallel.".to_string(),
                            is_warning: true,
                        }));
                    paused_any = true;
                }
            }
        }
        if paused_any {
            self.bus.emit(CoreEvent::AiControlUpdated);
        }
        paused_any
    }

    /// Exports `session_id`'s assistant thread as Markdown.
    pub fn export_thread_markdown(&self, session_id: Uuid) -> String {
        let state = self.agent_session_state(session_id);
        format_thread_markdown(&state)
    }

    pub(super) fn active_policy(&self) -> Policy {
        self.resolved_policies
            .get(&self.selected_policy)
            .cloned()
            .unwrap_or_else(|| ai_policy::builtin_profile(Profile::Observe))
    }

    pub(super) fn active_policy_profile_label(&self, policy: &Policy) -> String {
        match policy.profile {
            Profile::Observe => "observe",
            Profile::Operate => "operate",
            Profile::Oncall => "oncall",
            Profile::Yolo => "yolo",
        }
        .to_string()
    }
}
