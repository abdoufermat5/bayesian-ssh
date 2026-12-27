//! Real AI Jail & MCP Control Plane bridge for `bssh-gui-core`.
//!
//! Connects directly to `bayesian_ssh::services::ai`:
//! - Discovers live `bssh ai mcp` Unix control sockets (`<ai_dir>/runs/*.sock`)
//! - Sends real `Decide` (Approve / Deny), `Stop` (Kill Switch), `Resume`, and `RevokeGrant` commands
//! - Detects & installs MCP server entries across 7 AI clients (`install::run_install`)
//! - Runs real AST command analysis + policy evaluation + secret redaction (`ShellAnalyzer`, `DefaultPolicyEngine`, `SecretRedactor`)
//! - Verifies & reads the local Ed25519 + SHA-256 hash-chained audit log (`audit::verify`, `audit::read_entries`).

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
use bayesian_ssh::services::ai::policy::{self, DefaultPolicyEngine};
use bayesian_ssh::services::ai::redact::SecretRedactor;
use bayesian_ssh::services::ai::store::AiStore;
use bayesian_ssh::services::ai::types::{
    AiEvent, Analyzer, ApprovalOutcome, ApprovalRequest, ApprovalSubject, Decision, HostFacts,
    Policy, PolicyEngine, Profile, Redactor, RiskTag, StepAction, Tier, ToolCall, ToolName,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::events::{CoreEvent, EventBus};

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

/// Snapshot of live runs, approvals, and grants polled from `<ai_dir>/runs/*.sock`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LiveAiSnapshot {
    pub runs: Vec<LiveAiRun>,
    pub approvals: Vec<LiveApprovalItem>,
    pub grants: Vec<LiveGrantItem>,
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

/// Shared background control-socket watcher + static AI/MCP state for the active workspace.
pub struct AiControlPlane {
    live: Arc<Mutex<LiveAiSnapshot>>,
    watched_ai_dir: Arc<Mutex<PathBuf>>,
    stop_flag: Arc<AtomicBool>,
    pub mcp_clients: Vec<McpClientStatus>,
    pub policies: Vec<PolicySummary>,
    resolved_policies: HashMap<String, Policy>,
    pub selected_policy: String,
    pub audit_summary: AuditChainSummary,
    pub audit_entries: Vec<AuditLogLine>,
}

impl Drop for AiControlPlane {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
    }
}

impl AiControlPlane {
    /// Creates the control plane for `workspace` and starts the lightweight background socket watcher.
    pub fn start(workspace: &str, bus: EventBus) -> Self {
        let initial_dir = ai_dir_for_workspace(workspace);
        let live = Arc::new(Mutex::new(LiveAiSnapshot::default()));
        let watched_ai_dir = Arc::new(Mutex::new(initial_dir));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let bg_live = Arc::clone(&live);
        let bg_dir = Arc::clone(&watched_ai_dir);
        let bg_stop = Arc::clone(&stop_flag);

        let _ = thread::Builder::new()
            .name("bssh-ai-control-poller".to_string())
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                while !bg_stop.load(Ordering::Relaxed) {
                    let ai_dir = bg_dir
                        .lock()
                        .map(|g| g.clone())
                        .unwrap_or_else(|p| p.into_inner().clone());
                    let next = rt.block_on(poll_live_runs(&ai_dir));
                    let changed = {
                        let mut guard = bg_live.lock().unwrap_or_else(|p| p.into_inner());
                        if *guard != next {
                            *guard = next;
                            true
                        } else {
                            false
                        }
                    };
                    if changed {
                        bus.emit(CoreEvent::AiControlUpdated);
                    }
                    thread::sleep(Duration::from_millis(900));
                }
            });

        let mut plane = Self {
            live,
            watched_ai_dir,
            stop_flag,
            mcp_clients: Vec::new(),
            policies: Vec::new(),
            resolved_policies: HashMap::new(),
            selected_policy: "default".to_string(),
            audit_summary: AuditChainSummary::default(),
            audit_entries: Vec::new(),
        };
        plane.refresh_for_workspace(workspace);
        plane
    }

    /// Creates an inert in-memory control plane for unit tests (no background thread or disk scans).
    #[cfg(test)]
    pub fn inert() -> Self {
        Self {
            live: Arc::new(Mutex::new(LiveAiSnapshot::default())),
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
            audit_summary: AuditChainSummary {
                entries: 0,
                ok: true,
                first_bad: None,
                error: None,
            },
            audit_entries: Vec::new(),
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

    /// Returns a cloned snapshot of all currently running MCP agents, pending approvals, and grants.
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

    /// Reloads configured policies and verifies/reads the Ed25519 + SHA-256 audit log.
    pub fn refresh_policies_and_audit(&mut self, workspace: &str) {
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
        if !self.policies.iter().any(|p| p.name == self.selected_policy) {
            self.selected_policy = "default".to_string();
        }

        match audit::verify(&config) {
            Ok(report) => {
                self.audit_summary = AuditChainSummary {
                    entries: report.entries,
                    ok: report.ok,
                    first_bad: report.first_bad,
                    error: report.error,
                };
            }
            Err(err) => {
                self.audit_summary = AuditChainSummary {
                    entries: 0,
                    ok: false,
                    first_bad: None,
                    error: Some(err.to_string()),
                };
            }
        }

        self.audit_entries = audit::read_entries(&config)
            .unwrap_or_default()
            .into_iter()
            .rev()
            .take(40)
            .map(format_audit_entry)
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

        // Optimistically remove from cached snapshot immediately so the UI feels instant.
        if let Ok(mut live) = self.live.lock() {
            live.approvals.retain(|a| a.request_id != req_id_cache);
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
        })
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

    // Evaluate against a real in-memory AiStore + DefaultPolicyEngine.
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
            // Ensure preview-host is in scope so we evaluate command/path/profile rules cleanly.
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

async fn poll_live_runs(ai_dir: &std::path::Path) -> LiveAiSnapshot {
    // Fast-path: zero socket connects if no `.sock` files exist.
    if control_client::list_sockets(ai_dir).is_empty() {
        return LiveAiSnapshot::default();
    }

    let mut clients = control_client::connect_all(ai_dir, "bssh-gpui").await;
    let mut snapshot = LiveAiSnapshot::default();

    for client in &mut clients {
        #[cfg(unix)]
        {
            let pending = client.pending().await.unwrap_or_default();
            let grants = client.grants().await.unwrap_or_default();
            let hello = client.hello.clone();
            let socket_path = client.socket.clone();

            snapshot.runs.push(LiveAiRun {
                run_id: hello.run_id.clone(),
                client: hello.client.clone(),
                policy: hello.policy.clone(),
                started_at: hello.started_at.clone(),
                hosts: hello.hosts.clone(),
                pending_count: pending.len(),
                grant_count: grants.len(),
                socket_path: socket_path.clone(),
            });

            for req in pending {
                snapshot
                    .approvals
                    .push(approval_request_to_item(req, socket_path.clone()));
            }
            for g in grants {
                snapshot.grants.push(LiveGrantItem {
                    grant_id: g.grant_id,
                    run_id: hello.run_id.clone(),
                    socket_path: socket_path.clone(),
                    tool: format!("{:?}", g.tool),
                    host: g.hosts,
                    expires_at: g.expires_at,
                });
            }
        }
        #[cfg(not(unix))]
        {
            let _ = client;
        }
    }

    snapshot
}

fn approval_request_to_item(req: ApprovalRequest, socket_path: PathBuf) -> LiveApprovalItem {
    let tier_label = tier_short(req.tier).to_string();
    match req.subject {
        ApprovalSubject::Call { call, analysis } => {
            let host = call.host.unwrap_or_else(|| "local".to_string());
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

fn format_audit_entry(entry: AuditEntry) -> AuditLogLine {
    let hash_prefix = entry.hash.chars().take(10).collect();
    let ts = entry
        .ts
        .split_once('T')
        .map(|(_, rest)| rest.trim_end_matches('Z').chars().take(8).collect())
        .unwrap_or_else(|| entry.ts.clone());

    let (kind, summary, severity) = match entry.event {
        AiEvent::RunStarted { client, policy, .. } => (
            "RUN START".to_string(),
            format!("{client} · policy '{policy}'"),
            "info",
        ),
        AiEvent::RunEnded { reason, .. } => ("RUN END".to_string(), reason, "info"),
        AiEvent::Call { call, decision } => {
            let h = call.host.unwrap_or_else(|| "local".to_string());
            let (sev, dec) = match decision {
                Decision::Allow { .. } => ("ok", "ALLOW"),
                Decision::Ask { .. } => ("warn", "ASK"),
                Decision::Deny { .. } => ("err", "DENY"),
            };
            (format!("{:?}", call.tool), format!("{dec} · {h}"), sev)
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
            let jail_tag = if jailed == Some(true) {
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
            let sev = if exit_code == Some(0) { "ok" } else { "warn" };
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
                if applied { "applied" } else { "proposed" },
                &change_id[..change_id.len().min(8)]
            ),
            if applied { "ok" } else { "warn" },
        ),
        AiEvent::Paused { reason, .. } => ("BREAKER".to_string(), reason, "err"),
        AiEvent::Resumed { by, .. } => ("RESUMED".to_string(), format!("by {by}"), "ok"),
    };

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

        // 1. Safe read-only command is allowed under Observe.
        let ro = analyze_command_against_policy("systemctl status nginx", &observe);
        assert!(ro.is_read_only);
        assert_eq!(ro.verdict, "ALLOW");
        assert!(ro.risk_tags.iter().any(|t| t == "read"));

        // 2. Destructive pattern is hard-denied even under Operate.
        let destructive = analyze_command_against_policy("sudo rm -rf /", &operate);
        assert!(!destructive.is_read_only);
        assert_eq!(destructive.verdict, "DENY");
        assert!(destructive.wrappers.iter().any(|w| w == "sudo"));

        // 3. Secret path read is hard-denied by default deny_paths.
        let secret_read = analyze_command_against_policy("cat /etc/shadow", &observe);
        assert_eq!(secret_read.verdict, "DENY");

        // 4. Write/service change under Operate escalates to human approval (ASK).
        let restart = analyze_command_against_policy("systemctl restart nginx", &operate);
        assert!(
            restart.verdict.starts_with("ASK"),
            "expected ASK, got: {} ({})",
            restart.verdict,
            restart.verdict_reason
        );

        // 5. Embedded secret token is redacted in preview output.
        let with_token = analyze_command_against_policy(
            "curl -H 'Authorization: Bearer ghp_abcdefghijklmnopqrstuvwxyz0123456789' https://api.example.com",
            &operate,
        );
        assert_ne!(with_token.redacted_command, with_token.command);
        assert!(!with_token.redactions.is_empty());
    }
}
