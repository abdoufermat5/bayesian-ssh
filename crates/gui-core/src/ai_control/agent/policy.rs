//! Command AST analysis, policy evaluation, and impact/rollback guidance for agent commands.

use std::sync::Arc;

use bayesian_ssh::services::ai::analyzer::ShellAnalyzer;
use bayesian_ssh::services::ai::policy::DefaultPolicyEngine;
use bayesian_ssh::services::ai::store::AiStore;
use bayesian_ssh::services::ai::types::{
    Analyzer, Decision, HostFacts, Policy, PolicyEngine, RiskTag, ToolCall, ToolName,
};
use serde_json::json;
use uuid::Uuid;

use super::types::CommandEvaluation;
use crate::ai_control::format::risk_tag_label;
use crate::osc::is_likely_interactive_command;

/// Evaluates `cmd` using `ShellAnalyzer` + `DefaultPolicyEngine` + interactive heuristic.
///
/// - `auto_allowed = analysis.is_read_only() && !denied && !is_likely_interactive_command(cmd)`
/// - `is_destructive_or_denied = analysis.tags.contains(&RiskTag::Destructive) || denied`
#[must_use]
pub fn evaluate_agent_command(cmd: &str, policy: &Policy) -> CommandEvaluation {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return CommandEvaluation {
            command: String::new(),
            is_read_only: false,
            is_interactive: false,
            auto_allowed: false,
            is_destructive_or_denied: true,
            risk_tags: vec!["unknown".to_string()],
            risk_level: "high".to_string(),
            impact: "Empty command cannot be executed.".to_string(),
            rollback: "No rollback needed.".to_string(),
            reason: "Empty command".to_string(),
        };
    }

    let analyzer = ShellAnalyzer::new();
    let analysis = analyzer.analyze(trimmed);
    let is_interactive = is_likely_interactive_command(trimmed);
    let is_read_only = analysis.is_read_only();

    let decision = match AiStore::open_in_memory() {
        Ok(store) => {
            let engine = DefaultPolicyEngine::new(Arc::new(store));
            let tool = if is_read_only {
                ToolName::RunReadonly
            } else {
                ToolName::Run
            };
            let call = ToolCall {
                run_id: "gui-agent".to_string(),
                call_id: Uuid::new_v4().to_string(),
                tool,
                host: Some("session-host".to_string()),
                command: Some(trimmed.to_string()),
                path: None,
                args: json!({ "command": trimmed }),
            };
            let host = HostFacts {
                name: "session-host".to_string(),
                ..HostFacts::default()
            };
            let mut eval_policy = policy.clone();
            if eval_policy.scope.hosts.is_empty() && eval_policy.scope.tags.is_empty() {
                eval_policy.scope.hosts.push("*".to_string());
            } else if !eval_policy.scope.hosts.iter().any(|h| h == "*") {
                eval_policy.scope.hosts.push("session-host".to_string());
            }
            engine.decide(&eval_policy, &call, Some(&analysis), &host)
        }
        Err(err) => Decision::Deny {
            reason: format!("policy engine unavailable: {err}"),
        },
    };

    let denied = matches!(decision, Decision::Deny { .. });
    let has_destructive = analysis.tags.contains(&RiskTag::Destructive);
    let is_destructive_or_denied = has_destructive || denied;
    let auto_allowed = is_read_only && !denied && !is_interactive;

    let risk_tags: Vec<String> = analysis
        .tags
        .iter()
        .map(|t| risk_tag_label(*t).to_string())
        .collect();

    let risk_level = if is_destructive_or_denied
        || analysis.tags.contains(&RiskTag::Privilege)
        || analysis.tags.contains(&RiskTag::ExfilRisk)
    {
        "high".to_string()
    } else if analysis.tags.contains(&RiskTag::Write)
        || analysis.tags.contains(&RiskTag::ServiceChange)
        || analysis.tags.contains(&RiskTag::Network)
        || analysis.tags.contains(&RiskTag::Unknown)
        || is_interactive
    {
        "medium".to_string()
    } else {
        "low".to_string()
    };

    let (impact, rollback) = impact_and_rollback_hints(&analysis.tags, is_interactive);

    let base_reason = match decision {
        Decision::Allow { reason } => reason,
        Decision::Ask { reason, .. } => reason,
        Decision::Deny { reason } => reason,
    };
    let reason = if has_destructive && !denied {
        format!("Destructive command blocked from execution: {base_reason}")
    } else if is_interactive && is_read_only && !denied {
        "Interactive command requires direct terminal input; will not auto-execute.".to_string()
    } else {
        base_reason
    };

    CommandEvaluation {
        command: trimmed.to_string(),
        is_read_only,
        is_interactive,
        auto_allowed,
        is_destructive_or_denied,
        risk_tags,
        risk_level,
        impact,
        rollback,
        reason,
    }
}

fn impact_and_rollback_hints(
    tags: &std::collections::BTreeSet<RiskTag>,
    is_interactive: bool,
) -> (String, String) {
    if tags.contains(&RiskTag::Destructive) {
        (
            "Permanently deletes, overwrites, or disrupts data or system state.".to_string(),
            "No automatic rollback — restore from backup or snapshot.".to_string(),
        )
    } else if tags.contains(&RiskTag::Privilege) {
        (
            "Runs with elevated privileges (sudo/su/root) affecting system-wide state.".to_string(),
            "Reverse the privileged operation manually or restore modified system files."
                .to_string(),
        )
    } else if tags.contains(&RiskTag::ExfilRisk) {
        (
            "Transfers data or accesses sensitive credentials or remote endpoints.".to_string(),
            "Rotate any exposed credentials and revoke unintended remote uploads.".to_string(),
        )
    } else if tags.contains(&RiskTag::ServiceChange) {
        (
            "Starts, stops, reloads, or reconfigures a system service or container.".to_string(),
            "Restore the previous unit or container state (e.g. systemctl restart/revert)."
                .to_string(),
        )
    } else if tags.contains(&RiskTag::Write) {
        (
            "Modifies files, packages, or configuration on the host.".to_string(),
            "Revert modified files from backup/git or undo the file/package change.".to_string(),
        )
    } else if tags.contains(&RiskTag::Network) {
        (
            "Opens network connections or alters routing/firewall state.".to_string(),
            "Close the connection or restore the prior network/firewall configuration.".to_string(),
        )
    } else if tags.contains(&RiskTag::Unknown) {
        (
            "Shell command could not be statically proven read-only.".to_string(),
            "Inspect command effects manually and revert any unintended changes.".to_string(),
        )
    } else if is_interactive {
        (
            "Starts an interactive terminal program awaiting keyboard input.".to_string(),
            "Exit the interactive program (e.g. q or Ctrl+C).".to_string(),
        )
    } else {
        (
            "Read-only inspection; makes no changes to the host.".to_string(),
            "No rollback needed (read-only).".to_string(),
        )
    }
}
