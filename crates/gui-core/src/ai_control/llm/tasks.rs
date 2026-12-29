//! Background async LLM tasks: model discovery, connectivity tests, error diagnosis, synthesis.

use std::sync::Arc;
use std::thread;

use bayesian_ssh::services::ai::synthesis::{
    CommandSynthRequest, ErrorDiagnosisRequest, LlmBackend, diagnose_command_error,
    diagnose_offline_heuristics, list_llm_models, synthesize_command_offline,
    synthesize_shell_command, test_llm_backend,
};

use crate::ai_control::{AiControlPlane, run_control_io_value};
use crate::events::{CoreEvent, ToastLevel};

impl AiControlPlane {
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
