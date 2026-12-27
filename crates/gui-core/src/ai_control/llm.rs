//! Local-first, BYOK, and offline-heuristic LLM synthesis & command diagnosis bridge.

use std::sync::Arc;
use std::thread;

use anyhow::Result;
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::services::ai::synthesis::{
    CommandSynthRequest, ErrorDiagnosisRequest, LlmBackend, diagnose_command_error,
    diagnose_offline_heuristics, synthesize_command_offline, synthesize_shell_command,
    test_llm_backend,
};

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

    /// Clears the stored latest error diagnosis card.
    pub fn clear_diagnosis(&self) {
        if let Ok(mut guard) = self.synthesis.lock() {
            guard.latest_diagnosis = None;
            guard.diagnosis_busy = false;
        }
    }

    /// Returns a concise human-readable label for the configured LLM provider.
    pub fn llm_backend_label(&self) -> String {
        match &self.llm_backend {
            None => "Offline Heuristics".to_string(),
            Some(LlmBackend::Ollama { model, .. }) => format!("Ollama · {model}"),
            Some(LlmBackend::OpenAiCompatible {
                model, api_key_env, ..
            }) => format!("OpenAI-Compat · {model} (${api_key_env})"),
            Some(LlmBackend::Anthropic {
                model, api_key_env, ..
            }) => format!("Anthropic · {model} (${api_key_env})"),
            Some(LlmBackend::LocalMcp { .. }) => "Local MCP".to_string(),
        }
    }

    /// Checks whether the configured BYOK API-key env var is present (without reading its value).
    pub fn llm_env_var_status(&self) -> Option<(String, bool)> {
        match &self.llm_backend {
            Some(LlmBackend::OpenAiCompatible { api_key_env, .. })
            | Some(LlmBackend::Anthropic { api_key_env, .. }) => {
                let present = std::env::var(api_key_env)
                    .map(|v| !v.trim().is_empty())
                    .unwrap_or(false);
                Some((api_key_env.clone(), present))
            }
            _ => None,
        }
    }

    /// Persists the workspace LLM synthesis backend (`None` = offline heuristics; BYOK stores
    /// strictly the environment variable name, never raw API key material).
    pub fn set_llm_backend(&mut self, workspace: &str, backend: Option<LlmBackend>) -> Result<()> {
        let mut config = AppConfig::load(Some(workspace.to_string()))?;
        config.ai.llm_backend = backend.clone();
        config.save()?;
        self.llm_backend = backend;
        if let Ok(mut guard) = self.synthesis.lock() {
            guard.last_test = None;
        }
        Ok(())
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
    /// (with 100% pre-dispatch secret redaction and automatic offline heuristic fallback).
    pub fn diagnose_error_async(&self, req: ErrorDiagnosisRequest) {
        // Populate instant offline baseline immediately so the UI feels zero-latency.
        let instant = diagnose_offline_heuristics(&req, &[]);
        let Some(backend) = self.llm_backend.clone() else {
            if let Ok(mut guard) = self.synthesis.lock() {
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
        if let Ok(mut guard) = synth.lock() {
            guard.diagnosis_busy = true;
            guard.latest_diagnosis = Some(instant.clone());
        }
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
                        let toast_msg = format!(
                            "AI Diagnosis: {} ({} secrets redacted)",
                            diag.root_cause, diag.redactions_applied
                        );
                        if let Ok(mut guard) = synth.lock() {
                            guard.diagnosis_busy = false;
                            guard.latest_diagnosis = Some(diag);
                        }
                        bus.emit(CoreEvent::Toast {
                            level: ToastLevel::Success,
                            message: toast_msg,
                        });
                    }
                    Err(err) => {
                        if let Ok(mut guard) = synth.lock() {
                            guard.diagnosis_busy = false;
                            guard.latest_diagnosis = Some(instant);
                        }
                        bus.emit(CoreEvent::Toast {
                            level: ToastLevel::Warning,
                            message: format!("LLM unavailable ({err}); showing offline diagnosis"),
                        });
                    }
                }
                bus.emit(CoreEvent::AiControlUpdated);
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
        if let Ok(mut guard) = synth.lock() {
            guard.synth_busy = true;
        }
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
                        if let Ok(mut guard) = synth.lock() {
                            guard.synth_busy = false;
                            guard.latest_synth = Some(out);
                            guard.synth_revision = guard.synth_revision.wrapping_add(1);
                        }
                        bus.emit(CoreEvent::Toast {
                            level: ToastLevel::Success,
                            message: "Synthesized command loaded into AST Sandbox".to_string(),
                        });
                    }
                    Err(err) => {
                        let fallback = synthesize_command_offline(&fallback_req, &[]);
                        if let Ok(mut guard) = synth.lock() {
                            guard.synth_busy = false;
                            guard.latest_synth = Some(fallback);
                            guard.synth_revision = guard.synth_revision.wrapping_add(1);
                        }
                        bus.emit(CoreEvent::Toast {
                            level: ToastLevel::Warning,
                            message: format!("LLM unavailable ({err}); used offline synthesis"),
                        });
                    }
                }
                bus.emit(CoreEvent::AiControlUpdated);
            });
    }
}
