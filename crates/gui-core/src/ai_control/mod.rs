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

mod agent;
mod audit;
mod format;
mod ipc;
mod llm;
mod policy;
#[cfg(test)]
mod tests;

pub use agent::*;
pub use bayesian_ssh::services::ai::synthesis::LlmProfile;
pub use policy::analyze_command_against_policy;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread;

use anyhow::{Context, Result, anyhow};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::services::ai::install::{self, Client, InstallOptions};
use bayesian_ssh::services::ai::policy as ai_policy;
use bayesian_ssh::services::ai::synthesis::{CommandSynthResult, ErrorDiagnosisResult, LlmBackend};
use bayesian_ssh::services::ai::types::{Policy, Profile, ToolName};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::events::EventBus;
use audit::AuditState;
use format::client_display_label;
use ipc::run_control_supervisor;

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
    pub diagnosis_gen: u64,
    pub latest_diagnosis: Option<ErrorDiagnosisResult>,
    pub synth_busy: bool,
    pub synth_gen: u64,
    pub latest_synth: Option<CommandSynthResult>,
    pub synth_revision: u64,
    pub test_busy: bool,
    pub last_test: Option<(bool, String)>,
    pub models_busy: bool,
    pub models_gen: u64,
    pub available_models: Vec<String>,
    pub models_error: Option<String>,
}

/// Shared background control-socket subscriber + static AI/MCP state for the active workspace.
pub struct AiControlPlane {
    pub(super) live: Arc<Mutex<LiveAiSnapshot>>,
    pub(super) synthesis: Arc<Mutex<AiSynthesisState>>,
    pub(super) audit: Arc<Mutex<AuditState>>,
    pub(super) agent_sessions: Arc<Mutex<HashMap<Uuid, agent::SessionAgentRuntime>>>,
    pub(super) bus: EventBus,
    pub(super) watched_ai_dir: Arc<Mutex<PathBuf>>,
    pub(super) stop_flag: Arc<AtomicBool>,
    pub mcp_clients: Vec<McpClientStatus>,
    pub policies: Vec<PolicySummary>,
    pub(super) resolved_policies: HashMap<String, Policy>,
    pub selected_policy: String,
    pub llm_backend: Option<LlmBackend>,
    pub llm_profiles: Vec<LlmProfile>,
    pub active_llm_profile_id: Option<String>,
}

impl Drop for AiControlPlane {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Ok(guard) = self.agent_sessions.lock() {
            for rt in guard.values() {
                rt.cancel_flag.store(true, Ordering::SeqCst);
            }
        }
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
            agent_sessions: Arc::new(Mutex::new(HashMap::new())),
            bus,
            watched_ai_dir,
            stop_flag,
            mcp_clients: Vec::new(),
            policies: Vec::new(),
            resolved_policies: HashMap::new(),
            selected_policy: "default".to_string(),
            llm_backend: None,
            llm_profiles: Vec::new(),
            active_llm_profile_id: None,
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
            agent_sessions: Arc::new(Mutex::new(HashMap::new())),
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
                ai_policy::builtin_profile(Profile::Observe),
            )]),
            selected_policy: "default".to_string(),
            llm_backend: None,
            llm_profiles: Vec::new(),
            active_llm_profile_id: None,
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
        self.refresh_llm_profiles(workspace);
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
        let pol = ai_policy::resolve(&config, policy_name)
            .unwrap_or_else(|_| ai_policy::builtin_profile(Profile::Observe));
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
}

pub(super) fn ai_dir_for_workspace(workspace: &str) -> PathBuf {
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

pub(super) fn current_operator_name() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "operator".to_string())
}

pub(super) fn run_control_io<F>(fut: F) -> Result<()>
where
    F: std::future::Future<Output = Result<()>>,
{
    run_control_io_value(fut)
}

pub(super) fn run_control_io_value<F, T>(fut: F) -> Result<T>
where
    F: std::future::Future<Output = Result<T>>,
{
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("create control-socket runtime")?;
    rt.block_on(fut)
}
