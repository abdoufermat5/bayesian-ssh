//! Background Ed25519 + SHA-256 audit chain verification and policy reload.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use bayesian_ssh::config::AppConfig;
use bayesian_ssh::services::ai::audit;
use bayesian_ssh::services::ai::policy;

use super::format::{format_audit_entry, policy_summary};
use super::{AiControlPlane, AuditChainSummary, AuditLogLine, AuditSnapshot};
use crate::events::{CoreEvent, ToastLevel};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct AuditFileMeta {
    len: u64,
    modified: Option<std::time::SystemTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct AuditFingerprint {
    pub(super) audit_dir: PathBuf,
    pub(super) events: Option<AuditFileMeta>,
    pub(super) anchor: Option<AuditFileMeta>,
    pub(super) pub_key: Option<AuditFileMeta>,
    pub(super) priv_key: Option<AuditFileMeta>,
}

impl AuditFingerprint {
    pub(super) fn capture(config: &AppConfig) -> Self {
        let dir = audit::audit_dir(config);
        Self {
            events: file_meta(&dir.join("events.jsonl")),
            anchor: file_meta(&dir.join("anchor.json")),
            pub_key: file_meta(&dir.join("device.pub")),
            priv_key: file_meta(&dir.join("device.key")),
            audit_dir: dir,
        }
    }
}

fn file_meta(path: &std::path::Path) -> Option<AuditFileMeta> {
    let meta = std::fs::metadata(path).ok()?;
    Some(AuditFileMeta {
        len: meta.len(),
        modified: meta.modified().ok(),
    })
}

#[derive(Debug, Default)]
pub(crate) struct AuditState {
    pub(super) verifying: bool,
    pub(super) summary: AuditChainSummary,
    pub(super) entries: Vec<AuditLogLine>,
    pub(super) verified_fingerprint: Option<AuditFingerprint>,
    pub(super) generation: u64,
}

impl AiControlPlane {
    /// Returns a cloned snapshot of the current Ed25519 + SHA-256 audit verification state.
    pub fn audit_snapshot(&self) -> AuditSnapshot {
        let guard = self
            .audit
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        AuditSnapshot {
            verifying: guard.verifying,
            summary: guard.summary.clone(),
            entries: guard.entries.clone(),
        }
    }

    /// Reloads configured policies synchronously and triggers non-blocking background
    /// verification of the Ed25519 + SHA-256 audit log when the on-disk log changed.
    pub fn refresh_policies_and_audit(&mut self, workspace: &str) {
        self.refresh_policies_and_audit_inner(workspace, false, false);
    }

    /// Forces an immediate non-blocking background re-verification of the audit chain and
    /// emits a completion toast on the event bus.
    pub fn reverify_audit_async(&mut self, workspace: &str) {
        self.refresh_policies_and_audit_inner(workspace, true, true);
    }

    fn refresh_policies_and_audit_inner(
        &mut self,
        workspace: &str,
        force_verify: bool,
        emit_toast: bool,
    ) {
        let t_total = std::time::Instant::now();
        let Ok(config) = AppConfig::load(Some(workspace.to_string())) else {
            return;
        };

        let mut policies = Vec::new();
        let mut resolved = HashMap::new();
        if let Ok(default_pol) = policy::resolve(&config, "default") {
            policies.push(policy_summary("default", &default_pol));
            resolved.insert("default".to_string(), default_pol);
        }
        let mut names: Vec<String> = config
            .ai
            .policies
            .keys()
            .filter(|k| k.as_str() != "default")
            .cloned()
            .collect();
        names.sort();
        for name in names {
            if let Ok(pol) = policy::resolve(&config, &name) {
                policies.push(policy_summary(&name, &pol));
                resolved.insert(name, pol);
            }
        }
        self.policies = policies;
        self.resolved_policies = resolved;
        self.llm_backend = config.ai.llm_backend.clone();
        if !self.policies.iter().any(|p| p.name == self.selected_policy) {
            self.selected_policy = "default".to_string();
        }
        let policies_ms = t_total.elapsed().as_secs_f64() * 1000.0;

        let fingerprint = AuditFingerprint::capture(&config);
        let generation = {
            let mut guard = self
                .audit
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !force_verify && guard.verified_fingerprint.as_ref() == Some(&fingerprint) {
                tracing::debug!(
                    target: "bssh_perf",
                    workspace,
                    policies_ms = format_args!("{policies_ms:.2}"),
                    audit_cache_hit = true,
                    audit_entries = guard.summary.entries,
                    "AiControlPlane::refresh_policies_and_audit"
                );
                return;
            }
            guard.generation = guard.generation.wrapping_add(1);
            guard.verifying = true;
            if guard
                .verified_fingerprint
                .as_ref()
                .is_some_and(|prev| prev.audit_dir != fingerprint.audit_dir)
            {
                guard.summary = AuditChainSummary::default();
                guard.entries.clear();
                guard.verified_fingerprint = None;
            }
            guard.generation
        };

        let audit_state = Arc::clone(&self.audit);
        let bus = self.bus.clone();
        let ws_owned = workspace.to_string();
        let _ = thread::Builder::new()
            .name("bssh-audit-verify".to_string())
            .spawn(move || {
                let t_verify = std::time::Instant::now();
                let summary = match audit::verify(&config) {
                    Ok(report) => AuditChainSummary {
                        entries: report.entries,
                        ok: report.ok,
                        first_bad: report.first_bad,
                        error: report.error,
                    },
                    Err(err) => AuditChainSummary {
                        entries: 0,
                        ok: false,
                        first_bad: None,
                        error: Some(err.to_string()),
                    },
                };
                let verify_ms = t_verify.elapsed().as_secs_f64() * 1000.0;

                let t_read = std::time::Instant::now();
                let entries: Vec<AuditLogLine> = audit::read_entries(&config)
                    .unwrap_or_default()
                    .into_iter()
                    .rev()
                    .take(40)
                    .map(format_audit_entry)
                    .collect();
                let read_ms = t_read.elapsed().as_secs_f64() * 1000.0;

                tracing::debug!(
                    target: "bssh_perf",
                    workspace = %ws_owned,
                    audit_verify_bg_ms = format_args!("{verify_ms:.2}"),
                    audit_read_bg_ms = format_args!("{read_ms:.2}"),
                    audit_entries = summary.entries,
                    "AiControlPlane::audit_verify_bg"
                );

                let ok = summary.ok;
                let total_entries = summary.entries;
                let applied = {
                    let mut guard = audit_state
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    if guard.generation == generation {
                        guard.summary = summary;
                        guard.entries = entries;
                        guard.verified_fingerprint = Some(fingerprint);
                        guard.verifying = false;
                        true
                    } else {
                        false
                    }
                };

                if applied {
                    if emit_toast {
                        bus.emit(CoreEvent::Toast {
                            level: if ok {
                                ToastLevel::Success
                            } else {
                                ToastLevel::Error
                            },
                            message: if ok {
                                format!("Verified {total_entries} signed audit entries")
                            } else {
                                "Audit chain verification reported an integrity error".to_string()
                            },
                        });
                    }
                    bus.emit(CoreEvent::AiControlUpdated);
                }
            });

        tracing::debug!(
            target: "bssh_perf",
            workspace,
            policies_ms = format_args!("{policies_ms:.2}"),
            audit_spawned = true,
            "AiControlPlane::refresh_policies_and_audit"
        );
    }
}
