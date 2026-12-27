//! Real AI Jail & MCP Control Plane bridge for `bssh-gui-core`.
//!
//! Connects directly to `bayesian_ssh::services::ai`:
//! - Maintains persistent subscribed Unix control-socket streams (`ClientMsg::Subscribe`) to every
//!   live `bssh ai mcp` run under `<ai_dir>/runs/*.sock` so approvals, circuit-breaker pauses,
//!   live tool activity, and `handoff_session` payloads arrive in real time (and `handoff_session`
//!   reports `"status": "sent"` to connected MCP agents).
//! - Sends real `Decide` (Approve Once, Approve + Time-Boxed Grant, Deny), `Stop` (Kill Switch),
//!   `Resume`, and `RevokeGrant` commands over the Unix control socket.
//! - Detects, configures, and uninstalls MCP server entries across 7 AI clients (`install::run_install`).
//! - Persists workspace AI policy profiles (`observe` / `operate` / `oncall`) to `config.json`.
//! - Runs pure in-memory AST command analysis + policy evaluation + secret redaction.
//! - Verifies & reads the local Ed25519 + SHA-256 hash-chained audit log.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::services::ai::analyzer::ShellAnalyzer;
use bayesian_ssh::services::ai::audit::{self, AuditEntry};
use bayesian_ssh::services::ai::control_client::{self, ControlClient};
use bayesian_ssh::services::ai::install::{self, Client, InstallOptions};
use bayesian_ssh::services::ai::ipc::{HandoffPayload, ServerMsg};
use bayesian_ssh::services::ai::policy::{self, DefaultPolicyEngine};
use bayesian_ssh::services::ai::redact::SecretRedactor;
use bayesian_ssh::services::ai::store::AiStore;
use bayesian_ssh::services::ai::synthesis::{
    CommandSynthRequest, CommandSynthResult, ErrorDiagnosisRequest, ErrorDiagnosisResult,
    LlmBackend, diagnose_command_error, diagnose_offline_heuristics, synthesize_command_offline,
    synthesize_shell_command, test_llm_backend,
};
use bayesian_ssh::services::ai::types::{
    AiEvent, Analyzer, ApprovalOutcome, ApprovalRequest, ApprovalSubject, Decision, Grant,
    HostFacts, Policy, PolicyEngine, Profile, Redactor, RiskTag, StepAction, Tier, ToolCall,
    ToolName,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::events::{CoreEvent, EventBus, ToastLevel};

const MAX_LIVE_ACTIVITY: usize = 50;
const MAX_LIVE_HANDOFFS: usize = 12;

/// Live running `bssh ai mcp` agent discovered over its local Unix control socket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveAiRun {
    pub run_id: String,
    pub client: String,
    pub policy: String,
    pub started_at: String,
    pub hosts: Vec<String>,
    pub pending_count: usize,
    pub grant_count: usize,
    pub paused_reason: Option<String>,
    pub socket_path: PathBuf,
}

/// Real pending human-in-the-loop approval request from a running MCP agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveApprovalItem {
    pub request_id: String,
    pub run_id: String,
    pub socket_path: PathBuf,
    pub client: String,
    pub tier_label: String,
    pub host: String,
    pub tool: String,
    /// Present for single-tool calls so the operator can issue a time-boxed grant on approve.
    pub grant_tool: Option<ToolName>,
    pub title: String,
    pub command: String,
    pub diff_preview: String,
    pub reason: String,
    pub risk_tags: Vec<String>,
    pub risk_level: String,
    pub expires_at: String,
}

/// Active time-boxed permission grant on a running MCP agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveGrantItem {
    pub grant_id: String,
    pub run_id: String,
    pub socket_path: PathBuf,
    pub tool: String,
    pub host: String,
    pub expires_at: String,
}

/// Structured investigation handoff pushed from an MCP agent via `handoff_session`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveHandoffItem {
    pub handoff_id: String,
    pub run_id: String,
    pub client: String,
    pub host: String,
    pub summary: String,
    pub cwd: Option<String>,
    pub suggested_command: Option<String>,
    pub created_at: String,
}

/// Real-time streamed telemetry line received from a subscribed MCP agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveActivityItem {
    pub ts: String,
    pub run_id: String,
    pub client: String,
    pub kind: String,
    pub summary: String,
    pub severity: String,
}

/// Snapshot of live runs, approvals, grants, handoffs, and activity streamed over Unix IPC.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LiveAiSnapshot {
    pub runs: Vec<LiveAiRun>,
    pub approvals: Vec<LiveApprovalItem>,
    pub grants: Vec<LiveGrantItem>,
    pub handoffs: Vec<LiveHandoffItem>,
    pub activity: Vec<LiveActivityItem>,
}

/// Detected AI client configuration status (Claude Code, Cursor, VS Code, Codex, etc.).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpClientStatus {
    pub id: &'static str,
    pub label: &'static str,
    pub config_path: String,
    pub present: bool,
    pub configured: bool,
}

/// Named AI policy available in the active workspace (`default` + user policies).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicySummary {
    pub name: String,
    pub profile: String,
    pub calls_per_min: u32,
    pub changes_per_run: u32,
    pub allow_tunnels: bool,
}

/// Result of cryptographic verification of `<ai_dir>/audit/events.jsonl`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditChainSummary {
    pub entries: u64,
    pub ok: bool,
    pub first_bad: Option<u64>,
    pub error: Option<String>,
}

/// Snapshot of asynchronous Ed25519 + SHA-256 audit verification state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditSnapshot {
    pub verifying: bool,
    pub summary: AuditChainSummary,
    pub entries: Vec<AuditLogLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AuditFileMeta {
    len: u64,
    modified: Option<std::time::SystemTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AuditFingerprint {
    audit_dir: PathBuf,
    events: Option<AuditFileMeta>,
    anchor: Option<AuditFileMeta>,
    pub_key: Option<AuditFileMeta>,
    priv_key: Option<AuditFileMeta>,
}

impl AuditFingerprint {
    fn capture(config: &AppConfig) -> Self {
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
struct AuditState {
    verifying: bool,
    summary: AuditChainSummary,
    entries: Vec<AuditLogLine>,
    verified_fingerprint: Option<AuditFingerprint>,
    generation: u64,
}

/// Compact UI projection of one signed hash-chained `AuditEntry`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditLogLine {
    pub seq: u64,
    pub ts: String,
    pub kind: String,
    pub summary: String,
    pub hash_prefix: String,
    pub severity: &'static str,
}

/// Real-time AST analysis, secret redaction, and policy verdict for a tested shell command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSandboxPreview {
    pub command: String,
    pub redacted_command: String,
    pub redactions: Vec<(String, usize)>,
    pub parsed_commands: Vec<String>,
    pub wrappers: Vec<String>,
    pub risk_tags: Vec<String>,
    pub is_read_only: bool,
    pub unknown_reason: Option<String>,
    pub verdict: String,
    pub verdict_reason: String,
}

/// Async synthesis & LLM probe state shared between background worker threads and GPUI.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AiSynthesisState {
    pub diagnosis_busy: bool,
    pub latest_diagnosis: Option<ErrorDiagnosisResult>,
    pub synth_busy: bool,
    pub latest_synth: Option<CommandSynthResult>,
    pub synth_revision: u64,
    pub test_busy: bool,
    pub last_test: Option<(bool, String)>,
}

/// Shared background control-socket subscriber + static AI/MCP state for the active workspace.
pub struct AiControlPlane {
    live: Arc<Mutex<LiveAiSnapshot>>,
    synthesis: Arc<Mutex<AiSynthesisState>>,
    audit: Arc<Mutex<AuditState>>,
    bus: EventBus,
    watched_ai_dir: Arc<Mutex<PathBuf>>,
    stop_flag: Arc<AtomicBool>,
    pub mcp_clients: Vec<McpClientStatus>,
    pub policies: Vec<PolicySummary>,
    resolved_policies: HashMap<String, Policy>,
    pub selected_policy: String,
    pub llm_backend: Option<LlmBackend>,
}

impl Drop for AiControlPlane {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
    }
}

impl AiControlPlane {
    /// Creates the control plane for `workspace` and starts the persistent Unix IPC subscriber.
    pub fn start(workspace: &str, bus: EventBus) -> Self {
        let initial_dir = ai_dir_for_workspace(workspace);
        let mut plane = Self::spawn_watcher(initial_dir, bus);
        plane.refresh_for_workspace(workspace);
        plane
    }

    /// Starts the persistent Unix IPC subscriber pointed directly at `ai_dir` (used by tests).
    #[cfg(test)]
    pub(crate) fn start_with_dir(ai_dir: PathBuf, bus: EventBus) -> Self {
        Self::spawn_watcher(ai_dir, bus)
    }

    fn spawn_watcher(initial_dir: PathBuf, bus: EventBus) -> Self {
        let live = Arc::new(Mutex::new(LiveAiSnapshot::default()));
        let watched_ai_dir = Arc::new(Mutex::new(initial_dir));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let bg_live = Arc::clone(&live);
        let bg_dir = Arc::clone(&watched_ai_dir);
        let bg_stop = Arc::clone(&stop_flag);
        let bg_bus = bus.clone();

        let _ = thread::Builder::new()
            .name("bssh-ai-control-subscriber".to_string())
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                rt.block_on(run_control_supervisor(bg_dir, bg_live, bg_stop, bg_bus));
            });

        Self {
            live,
            synthesis: Arc::new(Mutex::new(AiSynthesisState::default())),
            audit: Arc::new(Mutex::new(AuditState::default())),
            bus,
            watched_ai_dir,
            stop_flag,
            mcp_clients: Vec::new(),
            policies: Vec::new(),
            resolved_policies: HashMap::new(),
            selected_policy: "default".to_string(),
            llm_backend: None,
        }
    }

    /// Creates an inert in-memory control plane for unit tests (no background thread or disk scans).
    #[cfg(test)]
    pub fn inert() -> Self {
        Self {
            live: Arc::new(Mutex::new(LiveAiSnapshot::default())),
            synthesis: Arc::new(Mutex::new(AiSynthesisState::default())),
            audit: Arc::new(Mutex::new(AuditState {
                verifying: false,
                summary: AuditChainSummary {
                    entries: 0,
                    ok: true,
                    first_bad: None,
                    error: None,
                },
                entries: Vec::new(),
                verified_fingerprint: None,
                generation: 0,
            })),
            bus: EventBus::new(),
            watched_ai_dir: Arc::new(Mutex::new(PathBuf::from("/tmp/bssh-test-ai"))),
            stop_flag: Arc::new(AtomicBool::new(true)),
            mcp_clients: Vec::new(),
            policies: vec![PolicySummary {
                name: "default".to_string(),
                profile: "observe".to_string(),
                calls_per_min: 30,
                changes_per_run: 0,
                allow_tunnels: false,
            }],
            resolved_policies: HashMap::from([(
                "default".to_string(),
                policy::builtin_profile(Profile::Observe),
            )]),
            selected_policy: "default".to_string(),
            llm_backend: None,
        }
    }

    /// Switches the watched `<ai_dir>` to `workspace` and refreshes clients, policies, and audit log.
    pub fn refresh_for_workspace(&mut self, workspace: &str) {
        let next_dir = ai_dir_for_workspace(workspace);
        if let Ok(mut guard) = self.watched_ai_dir.lock()
            && *guard != next_dir
        {
            *guard = next_dir;
            if let Ok(mut live) = self.live.lock() {
                *live = LiveAiSnapshot::default();
            }
        }
        self.refresh_mcp_clients();
        self.refresh_policies_and_audit(workspace);
    }

    /// Returns a cloned snapshot of all currently running MCP agents, approvals, grants, handoffs, and activity.
    pub fn snapshot(&self) -> LiveAiSnapshot {
        self.live
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|p| p.into_inner().clone())
    }

    /// Returns the number of live pending approvals waiting on running MCP agents.
    pub fn pending_count(&self) -> usize {
        self.live.lock().map(|g| g.approvals.len()).unwrap_or(0)
    }

    /// Dismisses a handoff banner from the in-memory live snapshot.
    pub fn dismiss_handoff(&self, handoff_id: &str) {
        if let Ok(mut live) = self.live.lock() {
            live.handoffs.retain(|h| h.handoff_id != handoff_id);
        }
    }

    /// Refreshes detected AI clients (`claude-code`, `cursor`, `vscode`, `codex`, etc.).
    pub fn refresh_mcp_clients(&mut self) {
        self.mcp_clients = install::detected_clients()
            .into_iter()
            .map(|d| McpClientStatus {
                id: d.client.name(),
                label: client_display_label(d.client),
                config_path: d.config_path.display().to_string(),
                present: d.present,
                configured: d.configured,
            })
            .collect();
    }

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

    /// Persists an updated policy profile (and optional tunnel toggle) to the workspace `config.json`
    /// and immediately refreshes the cached policies.
    pub fn set_policy_profile(
        &mut self,
        workspace: &str,
        policy_name: &str,
        profile: Profile,
        allow_tunnels: Option<bool>,
    ) -> Result<()> {
        let mut config = AppConfig::load(Some(workspace.to_string()))?;
        let existing = policy::resolve(&config, policy_name).ok();
        let mut updated = policy::builtin_profile(profile);
        if let Some(prev) = existing {
            updated.scope = prev.scope;
            if !prev.read_paths.is_empty() {
                updated.read_paths = prev.read_paths;
            }
            if !prev.deny_paths.is_empty() {
                updated.deny_paths = prev.deny_paths;
            }
            if !prev.deny.is_empty() {
                updated.deny = prev.deny;
            }
            updated.allow_tunnels = prev.allow_tunnels;
        }
        if let Some(tunnels) = allow_tunnels {
            updated.allow_tunnels = tunnels;
        }
        config.ai.policies.insert(policy_name.to_string(), updated);
        config.save()?;
        self.refresh_policies_and_audit(workspace);
        Ok(())
    }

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

    /// Installs or uninstalls the `bssh` MCP server entry in a detected AI client config.
    pub fn install_mcp_client(
        &mut self,
        workspace: &str,
        client_id: &str,
        policy_name: &str,
        guard: bool,
        uninstall: bool,
        known_hosts: &[String],
    ) -> Result<String> {
        let client = Client::parse(client_id)?;
        let config = AppConfig::load(Some(workspace.to_string()))?;
        let pol = policy::resolve(&config, policy_name)
            .unwrap_or_else(|_| policy::builtin_profile(Profile::Observe));
        let home = dirs::home_dir().ok_or_else(|| anyhow!("unable to locate home directory"))?;
        let ai_dir = bayesian_ssh::services::ai::ai_dir(&config);
        let bssh_bin = resolve_bssh_binary();

        let report = install::run_install(&InstallOptions {
            client,
            policy: policy_name,
            profile: pol.profile,
            environment: workspace,
            approval_timeout_secs: config.ai.approval_timeout_secs,
            guard,
            dry_run: false,
            uninstall,
            home: &home,
            bssh_bin: &bssh_bin,
            ai_dir: &ai_dir,
            known_hosts,
        })?;
        self.refresh_mcp_clients();
        Ok(report)
    }

    /// Sends a real `Approve` or `Deny` decision over the Unix control socket of a live MCP run.
    pub fn decide_live_approval(
        &self,
        socket_path: PathBuf,
        request_id: String,
        approve: bool,
        reason: Option<String>,
    ) -> Result<()> {
        let by = current_operator_name();
        let outcome = if approve {
            ApprovalOutcome::Approved {
                by,
                channel: "bssh-gpui".to_string(),
                grant: None,
            }
        } else {
            ApprovalOutcome::Denied { by, reason }
        };

        let req_id_cache = request_id.clone();
        run_control_io(async move {
            #[cfg(unix)]
            {
                let mut client = ControlClient::connect(&socket_path, "bssh-gpui").await?;
                client.decide(&request_id, outcome).await
            }
            #[cfg(not(unix))]
            {
                let _ = (socket_path, request_id, outcome);
                anyhow::bail!("Unix control sockets are not supported on this platform")
            }
        })?;

        if let Ok(mut live) = self.live.lock() {
            live.approvals.retain(|a| a.request_id != req_id_cache);
            sync_run_counts(&mut live);
        }
        Ok(())
    }

    /// Approves a single-tool request AND issues a time-boxed grant scoped to `(tool, host)`
    /// for `minutes` minutes (capped by the MCP server to its policy maximum).
    pub fn decide_live_approval_with_grant(
        &self,
        socket_path: PathBuf,
        request_id: String,
        tool: ToolName,
        host: String,
        minutes: i64,
    ) -> Result<()> {
        let by = current_operator_name();
        let expires_at =
            (Utc::now() + chrono::Duration::minutes(minutes.clamp(1, 480))).to_rfc3339();
        let grant = Grant {
            grant_id: format!("grant-{}", Uuid::new_v4().simple()),
            run_id: None,
            tool,
            hosts: host,
            target: None,
            expires_at,
        };
        let outcome = ApprovalOutcome::Approved {
            by,
            channel: "bssh-gpui".to_string(),
            grant: Some(grant),
        };

        let req_id_cache = request_id.clone();
        let sock_cache = socket_path.clone();
        let refreshed_grants = run_control_io_value(async move {
            #[cfg(unix)]
            {
                let mut client = ControlClient::connect(&socket_path, "bssh-gpui").await?;
                client.decide(&request_id, outcome).await?;
                let grants = client.grants().await.unwrap_or_default();
                Ok((client.hello.run_id, grants))
            }
            #[cfg(not(unix))]
            {
                let _ = (socket_path, request_id, outcome);
                anyhow::bail!("Unix control sockets are not supported on this platform")
            }
        })?;

        if let Ok(mut live) = self.live.lock() {
            live.approvals.retain(|a| a.request_id != req_id_cache);
            let (run_id, grants) = refreshed_grants;
            live.grants.retain(|g| g.socket_path != sock_cache);
            for g in grants {
                live.grants.push(LiveGrantItem {
                    grant_id: g.grant_id,
                    run_id: run_id.clone(),
                    socket_path: sock_cache.clone(),
                    tool: format!("{:?}", g.tool),
                    host: g.hosts,
                    expires_at: g.expires_at,
                });
            }
            sync_run_counts(&mut live);
        }
        Ok(())
    }

    /// Sends an immediate kill-switch `Stop` command to a live MCP run.
    pub fn stop_live_run(&self, socket_path: PathBuf, reason: &str) -> Result<()> {
        let reason = reason.to_string();
        let sock_cache = socket_path.clone();
        run_control_io(async move {
            #[cfg(unix)]
            {
                let mut client = ControlClient::connect(&socket_path, "bssh-gpui").await?;
                client.stop(&reason).await
            }
            #[cfg(not(unix))]
            {
                let _ = (socket_path, reason);
                anyhow::bail!("Unix control sockets are not supported on this platform")
            }
        })?;

        if let Ok(mut live) = self.live.lock() {
            live.runs.retain(|r| r.socket_path != sock_cache);
            live.approvals.retain(|a| a.socket_path != sock_cache);
            live.grants.retain(|g| g.socket_path != sock_cache);
        }
        Ok(())
    }

    /// Emergency kill-switch: stops every live MCP run in the active workspace.
    pub fn stop_all_runs(&self, reason: &str) -> usize {
        let sockets: Vec<PathBuf> = self
            .snapshot()
            .runs
            .into_iter()
            .map(|r| r.socket_path)
            .collect();
        let mut stopped = 0usize;
        for sock in sockets {
            if self.stop_live_run(sock, reason).is_ok() {
                stopped += 1;
            }
        }
        stopped
    }

    /// Sends `Resume` to clear a circuit-breaker pause on a live MCP run.
    pub fn resume_live_run(&self, socket_path: PathBuf) -> Result<()> {
        let by = current_operator_name();
        let sock_cache = socket_path.clone();
        run_control_io(async move {
            #[cfg(unix)]
            {
                let mut client = ControlClient::connect(&socket_path, "bssh-gpui").await?;
                client.resume(&by).await
            }
            #[cfg(not(unix))]
            {
                let _ = (socket_path, by);
                anyhow::bail!("Unix control sockets are not supported on this platform")
            }
        })?;
        if let Ok(mut live) = self.live.lock() {
            for run in &mut live.runs {
                if run.socket_path == sock_cache {
                    run.paused_reason = None;
                }
            }
        }
        Ok(())
    }

    /// Revokes an active time-boxed grant on a live MCP run.
    pub fn revoke_live_grant(&self, socket_path: PathBuf, grant_id: String) -> Result<()> {
        let grant_id_cache = grant_id.clone();
        run_control_io(async move {
            #[cfg(unix)]
            {
                let mut client = ControlClient::connect(&socket_path, "bssh-gpui").await?;
                client.revoke_grant(&grant_id).await
            }
            #[cfg(not(unix))]
            {
                let _ = (socket_path, grant_id);
                anyhow::bail!("Unix control sockets are not supported on this platform")
            }
        })?;
        if let Ok(mut live) = self.live.lock() {
            live.grants.retain(|g| g.grant_id != grant_id_cache);
            sync_run_counts(&mut live);
        }
        Ok(())
    }

    /// Analyzes a shell command in real time using cached workspace policies (zero disk I/O),
    /// `ShellAnalyzer` AST, `SecretRedactor`, and `DefaultPolicyEngine`.
    pub fn preview_command(&self, raw_cmd: &str) -> CommandSandboxPreview {
        let fallback;
        let policy = match self.resolved_policies.get(&self.selected_policy) {
            Some(p) => p,
            None => {
                fallback = policy::builtin_profile(Profile::Observe);
                &fallback
            }
        };
        analyze_command_against_policy(raw_cmd, policy)
    }
}

/// Pure function running the real `ShellAnalyzer`, `SecretRedactor`, and `DefaultPolicyEngine`
/// against a `Policy` (shared by live UI and unit tests).
pub fn analyze_command_against_policy(raw_cmd: &str, policy: &Policy) -> CommandSandboxPreview {
    let trimmed = raw_cmd.trim();
    if trimmed.is_empty() {
        return CommandSandboxPreview {
            command: String::new(),
            redacted_command: String::new(),
            redactions: Vec::new(),
            parsed_commands: Vec::new(),
            wrappers: Vec::new(),
            risk_tags: Vec::new(),
            is_read_only: true,
            unknown_reason: None,
            verdict: "IDLE".to_string(),
            verdict_reason: "Enter a shell command to inspect AST risk tags, secret redaction, and policy verdict.".to_string(),
        };
    }

    let analyzer = ShellAnalyzer::new();
    let analysis = analyzer.analyze(trimmed);
    let redactor = SecretRedactor::new(Vec::new(), &policy.redact);
    let (redacted_command, redactions) = redactor.redact(trimmed);

    let parsed_commands: Vec<String> = analysis
        .commands
        .iter()
        .map(|c| {
            if c.args.is_empty() {
                c.program.clone()
            } else {
                format!("{} {}", c.program, c.args.join(" "))
            }
        })
        .collect();
    let mut wrappers: Vec<String> = Vec::new();
    for cmd in &analysis.commands {
        for w in &cmd.wrappers {
            if !wrappers.contains(w) {
                wrappers.push(w.clone());
            }
        }
    }
    let risk_tags: Vec<String> = analysis
        .tags
        .iter()
        .map(|t| risk_tag_label(*t).to_string())
        .collect();

    let (verdict, verdict_reason) = match AiStore::open_in_memory() {
        Ok(store) => {
            let engine = DefaultPolicyEngine::new(Arc::new(store));
            let tool = if analysis.is_read_only() {
                ToolName::RunReadonly
            } else {
                ToolName::Run
            };
            let call = ToolCall {
                run_id: "sandbox-preview".to_string(),
                call_id: Uuid::new_v4().to_string(),
                tool,
                host: Some("preview-host".to_string()),
                command: Some(trimmed.to_string()),
                path: None,
                args: serde_json::json!({ "command": trimmed }),
            };
            let host = HostFacts {
                name: "preview-host".to_string(),
                ..HostFacts::default()
            };
            let mut eval_policy = policy.clone();
            if eval_policy.scope.hosts.is_empty() && eval_policy.scope.tags.is_empty() {
                eval_policy.scope.hosts.push("*".to_string());
            } else if !eval_policy.scope.hosts.iter().any(|h| h == "*") {
                eval_policy.scope.hosts.push("preview-host".to_string());
            }
            match engine.decide(&eval_policy, &call, Some(&analysis), &host) {
                Decision::Allow { reason } => ("ALLOW".to_string(), reason),
                Decision::Ask { tier, reason } => (format!("ASK ({})", tier_short(tier)), reason),
                Decision::Deny { reason } => ("DENY".to_string(), reason),
            }
        }
        Err(err) => (
            "ERROR".to_string(),
            format!("policy engine unavailable: {err}"),
        ),
    };

    CommandSandboxPreview {
        command: trimmed.to_string(),
        redacted_command,
        redactions: redactions.into_iter().map(|r| (r.kind, r.count)).collect(),
        parsed_commands,
        wrappers,
        risk_tags,
        is_read_only: analysis.is_read_only(),
        unknown_reason: analysis.unknown_reason,
        verdict,
        verdict_reason,
    }
}

/// Long-lived supervisor task: discovers `<ai_dir>/runs/*.sock` and maintains one persistent
/// subscribed connection (`ClientMsg::Subscribe`) per live run for instant push delivery.
async fn run_control_supervisor(
    watched_ai_dir: Arc<Mutex<PathBuf>>,
    live: Arc<Mutex<LiveAiSnapshot>>,
    stop_flag: Arc<AtomicBool>,
    bus: EventBus,
) {
    #[cfg(unix)]
    {
        let mut active_dir = watched_ai_dir
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|p| p.into_inner().clone());
        let mut tasks: HashMap<PathBuf, tokio::task::JoinHandle<()>> = HashMap::new();

        while !stop_flag.load(Ordering::Relaxed) {
            let desired_dir = watched_ai_dir
                .lock()
                .map(|g| g.clone())
                .unwrap_or_else(|p| p.into_inner().clone());
            if desired_dir != active_dir {
                for (_, handle) in tasks.drain() {
                    handle.abort();
                }
                active_dir = desired_dir;
                if let Ok(mut guard) = live.lock() {
                    *guard = LiveAiSnapshot::default();
                }
                bus.emit(CoreEvent::AiControlUpdated);
            }

            // Reap finished subscriber tasks.
            tasks.retain(|_, handle| !handle.is_finished());

            // Fast-path: zero connects when no `.sock` files exist.
            for sock in control_client::list_sockets(&active_dir) {
                if tasks.contains_key(&sock) {
                    continue;
                }
                let task_sock = sock.clone();
                let task_live = Arc::clone(&live);
                let task_bus = bus.clone();
                let handle = tokio::spawn(async move {
                    subscribe_single_run(task_sock, task_live, task_bus).await;
                });
                tasks.insert(sock, handle);
            }

            tokio::time::sleep(Duration::from_secs(2)).await;
        }

        for (_, handle) in tasks.drain() {
            handle.abort();
        }
    }

    #[cfg(not(unix))]
    {
        let _ = (watched_ai_dir, live, stop_flag, bus);
    }
}

#[cfg(unix)]
async fn subscribe_single_run(
    socket_path: PathBuf,
    live: Arc<Mutex<LiveAiSnapshot>>,
    bus: EventBus,
) {
    let mut client = match ControlClient::connect(&socket_path, "bssh-gpui").await {
        Ok(c) => c,
        Err(err) => {
            let stale = err
                .chain()
                .filter_map(|c| c.downcast_ref::<std::io::Error>())
                .any(|io| {
                    matches!(
                        io.kind(),
                        std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
                    )
                });
            if stale {
                let _ = std::fs::remove_file(&socket_path);
            }
            return;
        }
    };

    let initial_pending = client.pending().await.unwrap_or_default();
    let initial_grants = client.grants().await.unwrap_or_default();
    if client.subscribe().await.is_err() {
        return;
    }

    let hello = client.hello.clone();
    {
        let mut guard = live.lock().unwrap_or_else(|p| p.into_inner());
        guard.runs.retain(|r| r.socket_path != socket_path);
        guard.runs.push(LiveAiRun {
            run_id: hello.run_id.clone(),
            client: hello.client.clone(),
            policy: hello.policy.clone(),
            started_at: hello.started_at.clone(),
            hosts: hello.hosts.clone(),
            pending_count: initial_pending.len(),
            grant_count: initial_grants.len(),
            paused_reason: None,
            socket_path: socket_path.clone(),
        });

        guard.approvals.retain(|a| a.socket_path != socket_path);
        for req in initial_pending {
            guard
                .approvals
                .push(approval_request_to_item(req, socket_path.clone()));
        }

        guard.grants.retain(|g| g.socket_path != socket_path);
        for g in initial_grants {
            guard.grants.push(LiveGrantItem {
                grant_id: g.grant_id,
                run_id: hello.run_id.clone(),
                socket_path: socket_path.clone(),
                tool: format!("{:?}", g.tool),
                host: g.hosts,
                expires_at: g.expires_at,
            });
        }
        sync_run_counts(&mut guard);
    }
    bus.emit(CoreEvent::AiControlUpdated);

    loop {
        match client.recv().await {
            Ok(ServerMsg::NewRequest { request }) => {
                let item = approval_request_to_item(request, socket_path.clone());
                let toast_msg =
                    format!("MCP approval requested on {} ({})", item.host, item.client);
                {
                    let mut guard = live.lock().unwrap_or_else(|p| p.into_inner());
                    if !guard
                        .approvals
                        .iter()
                        .any(|a| a.request_id == item.request_id)
                    {
                        guard.approvals.push(item);
                    }
                    sync_run_counts(&mut guard);
                }
                bus.emit(CoreEvent::Toast {
                    level: ToastLevel::Warning,
                    message: toast_msg,
                });
                bus.emit(CoreEvent::AiControlUpdated);
            }
            Ok(ServerMsg::Event { event }) => {
                let mut toast: Option<(ToastLevel, String)> = None;
                {
                    let mut guard = live.lock().unwrap_or_else(|p| p.into_inner());

                    // Update live state for approvals, breaker pause/resume, and handoff_session.
                    match &event {
                        AiEvent::Approval { request_id, .. } => {
                            guard.approvals.retain(|a| a.request_id != *request_id);
                        }
                        AiEvent::Paused { reason, .. } => {
                            for r in &mut guard.runs {
                                if r.socket_path == socket_path {
                                    r.paused_reason = Some(reason.clone());
                                }
                            }
                            toast = Some((
                                ToastLevel::Error,
                                format!("AI circuit breaker paused {}: {reason}", hello.client),
                            ));
                        }
                        AiEvent::Resumed { by, .. } => {
                            for r in &mut guard.runs {
                                if r.socket_path == socket_path {
                                    r.paused_reason = None;
                                }
                            }
                            toast = Some((
                                ToastLevel::Success,
                                format!("AI run {} resumed by {by}", hello.client),
                            ));
                        }
                        AiEvent::Call { call, .. } if call.tool == ToolName::HandoffSession => {
                            if let Ok(payload) =
                                serde_json::from_value::<HandoffPayload>(call.args.clone())
                            {
                                let item = LiveHandoffItem {
                                    handoff_id: payload.handoff_id.clone(),
                                    run_id: payload.run_id,
                                    client: hello.client.clone(),
                                    host: payload.host.clone(),
                                    summary: payload.summary.clone(),
                                    cwd: payload.cwd,
                                    suggested_command: payload.suggested_command,
                                    created_at: payload.created_at,
                                };
                                guard.handoffs.retain(|h| h.handoff_id != item.handoff_id);
                                guard.handoffs.insert(0, item);
                                guard.handoffs.truncate(MAX_LIVE_HANDOFFS);
                                toast = Some((
                                    ToastLevel::Info,
                                    format!(
                                        "AI Handoff on {} ({}): {}",
                                        payload.host, hello.client, payload.summary
                                    ),
                                ));
                            }
                        }
                        _ => {}
                    }

                    let (kind, summary, sev) = summarize_ai_event(&event);
                    guard.activity.insert(
                        0,
                        LiveActivityItem {
                            ts: Utc::now().format("%H:%M:%S").to_string(),
                            run_id: hello.run_id.clone(),
                            client: hello.client.clone(),
                            kind,
                            summary,
                            severity: sev.to_string(),
                        },
                    );
                    guard.activity.truncate(MAX_LIVE_ACTIVITY);
                    sync_run_counts(&mut guard);
                }
                if let Some((level, message)) = toast {
                    bus.emit(CoreEvent::Toast { level, message });
                }
                bus.emit(CoreEvent::AiControlUpdated);
            }
            Ok(ServerMsg::Pending { requests }) => {
                let mut guard = live.lock().unwrap_or_else(|p| p.into_inner());
                guard.approvals.retain(|a| a.socket_path != socket_path);
                for req in requests {
                    guard
                        .approvals
                        .push(approval_request_to_item(req, socket_path.clone()));
                }
                sync_run_counts(&mut guard);
                bus.emit(CoreEvent::AiControlUpdated);
            }
            Ok(ServerMsg::Grants { grants }) => {
                let mut guard = live.lock().unwrap_or_else(|p| p.into_inner());
                guard.grants.retain(|g| g.socket_path != socket_path);
                for g in grants {
                    guard.grants.push(LiveGrantItem {
                        grant_id: g.grant_id,
                        run_id: hello.run_id.clone(),
                        socket_path: socket_path.clone(),
                        tool: format!("{:?}", g.tool),
                        host: g.hosts,
                        expires_at: g.expires_at,
                    });
                }
                sync_run_counts(&mut guard);
                bus.emit(CoreEvent::AiControlUpdated);
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }

    // Run disconnected: remove active run, pending approvals, and grants, while keeping
    // any delivered handoffs and recent activity visible to the operator.
    {
        let mut guard = live.lock().unwrap_or_else(|p| p.into_inner());
        guard.runs.retain(|r| r.socket_path != socket_path);
        guard.approvals.retain(|a| a.socket_path != socket_path);
        guard.grants.retain(|g| g.socket_path != socket_path);
    }
    bus.emit(CoreEvent::AiControlUpdated);
}

fn sync_run_counts(snapshot: &mut LiveAiSnapshot) {
    for run in &mut snapshot.runs {
        run.pending_count = snapshot
            .approvals
            .iter()
            .filter(|a| a.socket_path == run.socket_path)
            .count();
        run.grant_count = snapshot
            .grants
            .iter()
            .filter(|g| g.socket_path == run.socket_path)
            .count();
    }
}

fn approval_request_to_item(req: ApprovalRequest, socket_path: PathBuf) -> LiveApprovalItem {
    let tier_label = tier_short(req.tier).to_string();
    match req.subject {
        ApprovalSubject::Call { call, analysis } => {
            let host = call.host.unwrap_or_else(|| "local".to_string());
            let grant_tool = Some(call.tool);
            let tool = format!("{:?}", call.tool);
            let command = call
                .command
                .or(call.path)
                .unwrap_or_else(|| call.args.to_string());
            let risk_tags: Vec<String> = analysis
                .as_ref()
                .map(|a| {
                    a.tags
                        .iter()
                        .map(|t| risk_tag_label(*t).to_string())
                        .collect()
                })
                .unwrap_or_default();
            let risk_level = compute_risk_level(analysis.as_ref().map(|a| &a.tags));
            LiveApprovalItem {
                request_id: req.request_id,
                run_id: req.run_id,
                socket_path,
                client: req.client,
                tier_label,
                host,
                tool: tool.clone(),
                grant_tool,
                title: format!("{tool} command"),
                command,
                diff_preview: String::new(),
                reason: if req.reason.is_empty() {
                    "Policy requires explicit out-of-band human sign-off".to_string()
                } else {
                    req.reason
                },
                risk_tags,
                risk_level,
                expires_at: req.expires_at,
            }
        }
        ApprovalSubject::Plan {
            plan,
            plan_hash,
            analyses,
        } => {
            let host = plan
                .steps
                .iter()
                .find_map(|s| s.host.clone())
                .unwrap_or_else(|| "multi-host".to_string());
            let mut diff_lines = Vec::new();
            for step in &plan.steps {
                match &step.action {
                    StepAction::Run { command } => {
                        diff_lines.push(format!("+ [{}] run: {command}", step.id));
                    }
                    StepAction::EditFile { path, patch } => {
                        diff_lines.push(format!("@@ [{}] edit {path} @@", step.id));
                        diff_lines.push(patch.clone());
                    }
                    StepAction::Service { unit, action } => {
                        diff_lines.push(format!("+ [{}] service {action:?} {unit}", step.id));
                    }
                    StepAction::Undo { step: target } => {
                        diff_lines.push(format!("- [{}] undo {target}", step.id));
                    }
                }
            }
            let mut tags = std::collections::BTreeSet::new();
            for a in analyses.iter().flatten() {
                tags.extend(a.tags.iter().copied());
            }
            let risk_level = compute_risk_level(Some(&tags));
            let risk_tags: Vec<String> = tags
                .iter()
                .map(|t| risk_tag_label(*t).to_string())
                .collect();
            LiveApprovalItem {
                request_id: req.request_id,
                run_id: req.run_id,
                socket_path,
                client: req.client,
                tier_label,
                host,
                tool: "propose_change".to_string(),
                grant_tool: None,
                title: plan.title,
                command: format!(
                    "{} step(s) · {} verify · {} rollback · sha256:{}",
                    plan.steps.len(),
                    plan.verify.len(),
                    plan.rollback.len(),
                    &plan_hash[..plan_hash.len().min(10)]
                ),
                diff_preview: diff_lines.join("\n"),
                reason: plan.reason,
                risk_tags,
                risk_level,
                expires_at: req.expires_at,
            }
        }
        ApprovalSubject::Access {
            scope,
            reason,
            duration,
        } => LiveApprovalItem {
            request_id: req.request_id,
            run_id: req.run_id,
            socket_path,
            client: req.client,
            tier_label,
            host: if scope.hosts.is_empty() {
                scope.tags.join(", ")
            } else {
                scope.hosts.join(", ")
            },
            tool: "request_access".to_string(),
            grant_tool: None,
            title: format!("Temporary scope grant ({duration})"),
            command: format!("hosts={:?} tags={:?}", scope.hosts, scope.tags),
            diff_preview: String::new(),
            reason,
            risk_tags: vec!["privilege".to_string()],
            risk_level: "high".to_string(),
            expires_at: req.expires_at,
        },
    }
}

fn summarize_ai_event(event: &AiEvent) -> (String, String, &'static str) {
    match event {
        AiEvent::RunStarted { client, policy, .. } => (
            "RUN START".to_string(),
            format!("{client} · policy '{policy}'"),
            "info",
        ),
        AiEvent::RunEnded { reason, .. } => ("RUN END".to_string(), reason.clone(), "info"),
        AiEvent::Call { call, decision } => {
            let h = call.host.as_deref().unwrap_or("local");
            let (sev, dec) = match decision {
                Decision::Allow { .. } => ("ok", "ALLOW"),
                Decision::Ask { .. } => ("warn", "ASK"),
                Decision::Deny { .. } => ("err", "DENY"),
            };
            let detail = call
                .command
                .as_deref()
                .or(call.path.as_deref())
                .map(|s| format!(" · {s}"))
                .unwrap_or_default();
            (
                format!("{:?}", call.tool),
                format!("{dec} · {h}{detail}"),
                sev,
            )
        }
        AiEvent::Approval {
            request_id,
            outcome,
            ..
        } => {
            let (sev, label) = match outcome {
                ApprovalOutcome::Approved { by, .. } => ("ok", format!("APPROVED by {by}")),
                ApprovalOutcome::Denied { by, .. } => ("err", format!("DENIED by {by}")),
                ApprovalOutcome::Expired => ("warn", "EXPIRED".to_string()),
            };
            (
                "APPROVAL".to_string(),
                format!("{label} ({})", &request_id[..request_id.len().min(8)]),
                sev,
            )
        }
        AiEvent::Result {
            exit_code,
            redactions,
            jailed,
            ..
        } => {
            let code = exit_code.map_or_else(|| "timeout".to_string(), |c| format!("exit {c}"));
            let jail_tag = if *jailed == Some(true) {
                " · jailed"
            } else {
                ""
            };
            let red_count: usize = redactions.iter().map(|r| r.count).sum();
            let red_tag = if red_count > 0 {
                format!(" · {red_count} redacted")
            } else {
                String::new()
            };
            let sev = if *exit_code == Some(0) { "ok" } else { "warn" };
            (
                "RESULT".to_string(),
                format!("{code}{jail_tag}{red_tag}"),
                sev,
            )
        }
        AiEvent::Change {
            change_id, applied, ..
        } => (
            "CHANGE".to_string(),
            format!(
                "{} {}",
                if *applied { "applied" } else { "proposed" },
                &change_id[..change_id.len().min(8)]
            ),
            if *applied { "ok" } else { "warn" },
        ),
        AiEvent::Paused { reason, .. } => ("BREAKER".to_string(), reason.clone(), "err"),
        AiEvent::Resumed { by, .. } => ("RESUMED".to_string(), format!("by {by}"), "ok"),
    }
}

fn format_audit_entry(entry: AuditEntry) -> AuditLogLine {
    let hash_prefix = entry.hash.chars().take(10).collect();
    let ts = entry
        .ts
        .split_once('T')
        .map(|(_, rest)| rest.trim_end_matches('Z').chars().take(8).collect())
        .unwrap_or_else(|| entry.ts.clone());

    let (kind, summary, severity) = summarize_ai_event(&entry.event);

    AuditLogLine {
        seq: entry.seq,
        ts,
        kind,
        summary,
        hash_prefix,
        severity,
    }
}

fn policy_summary(name: &str, pol: &Policy) -> PolicySummary {
    PolicySummary {
        name: name.to_string(),
        profile: match pol.profile {
            Profile::Observe => "observe",
            Profile::Operate => "operate",
            Profile::Oncall => "oncall",
            Profile::Yolo => "yolo",
        }
        .to_string(),
        calls_per_min: pol.budgets.calls_per_min,
        changes_per_run: pol.budgets.changes_per_run,
        allow_tunnels: pol.allow_tunnels,
    }
}

fn client_display_label(client: Client) -> &'static str {
    match client {
        Client::ClaudeCode => "Claude Code",
        Client::Codex => "OpenAI Codex",
        Client::Cursor => "Cursor",
        Client::Vscode => "VS Code",
        Client::ClaudeDesktop => "Claude Desktop",
        Client::Omp => "Oh My Pi (omp)",
        Client::Antigravity => "Antigravity",
    }
}

fn tier_short(tier: Tier) -> &'static str {
    match tier {
        Tier::InClient => "T1 In-Client",
        Tier::OutOfBand => "T2 Out-of-Band",
        Tier::TwoPerson => "T3 Two-Person",
    }
}

fn risk_tag_label(tag: RiskTag) -> &'static str {
    match tag {
        RiskTag::Read => "read",
        RiskTag::Write => "write",
        RiskTag::ServiceChange => "service-change",
        RiskTag::Destructive => "destructive",
        RiskTag::Privilege => "privilege",
        RiskTag::Network => "network",
        RiskTag::ExfilRisk => "exfil-risk",
        RiskTag::Unknown => "unknown",
    }
}

fn compute_risk_level(tags: Option<&std::collections::BTreeSet<RiskTag>>) -> String {
    let Some(tags) = tags else {
        return "medium".to_string();
    };
    if tags.contains(&RiskTag::Destructive)
        || tags.contains(&RiskTag::Privilege)
        || tags.contains(&RiskTag::ExfilRisk)
    {
        "high".to_string()
    } else if tags.contains(&RiskTag::Write)
        || tags.contains(&RiskTag::ServiceChange)
        || tags.contains(&RiskTag::Unknown)
    {
        "medium".to_string()
    } else {
        "low".to_string()
    }
}

fn ai_dir_for_workspace(workspace: &str) -> PathBuf {
    AppConfig::load(Some(workspace.to_string()))
        .map(|cfg| bayesian_ssh::services::ai::ai_dir(&cfg))
        .unwrap_or_else(|_| {
            dirs::config_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("bayesian-ssh")
                .join("environments")
                .join(workspace)
                .join("ai")
        })
}

fn resolve_bssh_binary() -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join(if cfg!(windows) { "bssh.exe" } else { "bssh" });
        if sibling.exists() {
            return sibling;
        }
    }
    PathBuf::from("bssh")
}

fn current_operator_name() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "operator".to_string())
}

fn run_control_io<F>(fut: F) -> Result<()>
where
    F: std::future::Future<Output = Result<()>>,
{
    run_control_io_value(fut)
}

fn run_control_io_value<F, T>(fut: F) -> Result<T>
where
    F: std::future::Future<Output = Result<T>>,
{
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("create control-socket runtime")?;
    rt.block_on(fut)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_sandbox_preview_classifies_read_write_destructive_and_redacts_secrets() {
        let observe = policy::builtin_profile(Profile::Observe);
        let operate = policy::builtin_profile(Profile::Operate);

        let ro = analyze_command_against_policy("systemctl status nginx", &observe);
        assert!(ro.is_read_only);
        assert_eq!(ro.verdict, "ALLOW");
        assert!(ro.risk_tags.iter().any(|t| t == "read"));

        let destructive = analyze_command_against_policy("sudo rm -rf /", &operate);
        assert!(!destructive.is_read_only);
        assert_eq!(destructive.verdict, "DENY");
        assert!(destructive.wrappers.iter().any(|w| w == "sudo"));

        let secret_read = analyze_command_against_policy("cat /etc/shadow", &observe);
        assert_eq!(secret_read.verdict, "DENY");

        let restart = analyze_command_against_policy("systemctl restart nginx", &operate);
        assert!(
            restart.verdict.starts_with("ASK"),
            "expected ASK, got: {} ({})",
            restart.verdict,
            restart.verdict_reason
        );

        let with_token = analyze_command_against_policy(
            "curl -H 'Authorization: Bearer ghp_abcdefghijklmnopqrstuvwxyz0123456789' https://api.example.com",
            &operate,
        );
        assert_ne!(with_token.redacted_command, with_token.command);
        assert!(!with_token.redactions.is_empty());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn live_ipc_subscriber_receives_handoffs_and_approves_requests_end_to_end() {
        use bayesian_ssh::services::ai::approval::{LocalBroker, RunInfo, serve_control};
        use bayesian_ssh::services::ai::types::ApprovalBroker;

        let tmp = tempfile::tempdir().unwrap();
        let ai_dir = tmp.path().join("ai");
        let run_id = "run-live-test-01".to_string();
        let sock = control_client::socket_path(&ai_dir, &run_id);

        let store = Arc::new(AiStore::open_in_memory().unwrap());
        let run_info = RunInfo {
            run_id: run_id.clone(),
            client: "Claude Code 2.1".to_string(),
            policy: "operate".to_string(),
            started_at: Utc::now().to_rfc3339(),
            on_behalf_of: "alice".to_string(),
            hosts: vec!["prod-web-01".to_string()],
        };
        let broker =
            Arc::new(LocalBroker::new(store, run_info.clone(), None, 15).without_notifications());
        let (events_tx, _) = tokio::sync::broadcast::channel::<AiEvent>(32);
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);

        let srv_broker = Arc::clone(&broker);
        let srv_events = events_tx.clone();
        let srv_handle = tokio::spawn(async move {
            let _ = serve_control(
                sock,
                run_info,
                srv_broker,
                srv_events,
                stop_rx,
                Arc::new(|_| Ok(())),
            )
            .await;
        });

        let bus = EventBus::new();
        let plane = AiControlPlane::start_with_dir(ai_dir.clone(), bus);

        // Wait up to 3s for the persistent subscriber to connect and send ClientMsg::Subscribe.
        let mut subscribed = false;
        for _ in 0..60 {
            if events_tx.receiver_count() > 0 && !plane.snapshot().runs.is_empty() {
                subscribed = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            subscribed,
            "AiControlPlane should subscribe to live control socket"
        );

        // 1. Push a real `handoff_session` event over IPC and verify immediate delivery.
        let payload = HandoffPayload {
            handoff_id: "handoff-42".to_string(),
            run_id: run_id.clone(),
            host: "prod-web-01".to_string(),
            summary: "Nginx worker OOMed; inspect journal before restart".to_string(),
            cwd: Some("/etc/nginx".to_string()),
            suggested_command: Some("journalctl -u nginx -n 50".to_string()),
            created_at: Utc::now().to_rfc3339(),
        };
        let _ = events_tx.send(AiEvent::Call {
            call: ToolCall {
                run_id: run_id.clone(),
                call_id: "call-h1".to_string(),
                tool: ToolName::HandoffSession,
                host: Some("prod-web-01".to_string()),
                command: payload.suggested_command.clone(),
                path: payload.cwd.clone(),
                args: serde_json::to_value(&payload).unwrap(),
            },
            decision: Decision::Allow {
                reason: "handoff".to_string(),
            },
        });

        let mut got_handoff = false;
        for _ in 0..40 {
            let snap = plane.snapshot();
            if snap.handoffs.iter().any(|h| h.handoff_id == "handoff-42") {
                got_handoff = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(
            got_handoff,
            "expected pushed HandoffPayload in LiveAiSnapshot"
        );

        // 2. Submit a real pending ApprovalRequest and approve it via `decide_live_approval`.
        let req = ApprovalRequest {
            request_id: "req-99".to_string(),
            run_id: run_id.clone(),
            client: "Claude Code 2.1".to_string(),
            tier: Tier::OutOfBand,
            subject: ApprovalSubject::Call {
                call: ToolCall {
                    run_id: run_id.clone(),
                    call_id: "call-r1".to_string(),
                    tool: ToolName::Service,
                    host: Some("prod-web-01".to_string()),
                    command: Some("systemctl restart nginx".to_string()),
                    path: None,
                    args: serde_json::json!({ "unit": "nginx", "action": "restart" }),
                },
                analysis: None,
            },
            created_at: Utc::now().to_rfc3339(),
            expires_at: (Utc::now() + chrono::Duration::minutes(5)).to_rfc3339(),
            reason: "service restart requires human sign-off".to_string(),
        };
        let req_broker = Arc::clone(&broker);
        let outcome_task = tokio::spawn(async move { req_broker.request(req).await });

        let mut approval_sock = None;
        for _ in 0..40 {
            if let Some(a) = plane
                .snapshot()
                .approvals
                .into_iter()
                .find(|a| a.request_id == "req-99")
            {
                approval_sock = Some(a.socket_path);
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let approval_sock = approval_sock.expect("expected live approval in snapshot");

        // Decide on a blocking thread so `run_control_io`'s nested runtime doesn't clash with #[tokio::test].
        let decide_res = tokio::task::spawn_blocking(move || {
            plane.decide_live_approval(approval_sock, "req-99".to_string(), true, None)
        })
        .await
        .unwrap();
        assert!(decide_res.is_ok(), "decide failed: {decide_res:?}");

        let outcome = outcome_task.await.unwrap().unwrap();
        assert!(
            matches!(outcome, ApprovalOutcome::Approved { .. }),
            "expected Approved outcome, got {outcome:?}"
        );

        let _ = stop_tx.send(true);
        let _ = srv_handle.await;
    }

    #[test]
    fn audit_fingerprint_detects_log_growth_and_key_changes() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = AppConfig {
            database_path: dir.path().join("env").join("bssh.db"),
            ..Default::default()
        };
        let audit_dir = audit::audit_dir(&cfg);
        std::fs::create_dir_all(&audit_dir).unwrap();

        let fp_empty = AuditFingerprint::capture(&cfg);
        assert!(fp_empty.events.is_none());

        std::fs::write(audit_dir.join("events.jsonl"), "{}\n").unwrap();
        let fp_one = AuditFingerprint::capture(&cfg);
        assert_ne!(fp_empty, fp_one);
        assert_eq!(fp_one, AuditFingerprint::capture(&cfg));

        std::fs::write(audit_dir.join("events.jsonl"), "{}\n{}\n").unwrap();
        let fp_two = AuditFingerprint::capture(&cfg);
        assert_ne!(fp_one, fp_two);
    }
}
