//! Workspace policy profile persistence and real-time AST command sandbox preview.

use std::sync::Arc;

use anyhow::Result;
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::services::ai::analyzer::ShellAnalyzer;
use bayesian_ssh::services::ai::policy::{self, DefaultPolicyEngine};
use bayesian_ssh::services::ai::redact::SecretRedactor;
use bayesian_ssh::services::ai::store::AiStore;
use bayesian_ssh::services::ai::types::{
    Analyzer, Decision, HostFacts, Policy, PolicyEngine, Profile, Redactor, ToolCall, ToolName,
};
use uuid::Uuid;

use super::format::{risk_tag_label, tier_short};
use super::{AiControlPlane, CommandSandboxPreview};

impl AiControlPlane {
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
