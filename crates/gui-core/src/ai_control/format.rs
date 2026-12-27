//! Projection and formatting helpers for AI approvals, events, audit lines, and policies.

use std::path::PathBuf;

use bayesian_ssh::services::ai::audit::AuditEntry;
use bayesian_ssh::services::ai::install::Client;
use bayesian_ssh::services::ai::types::{
    AiEvent, ApprovalOutcome, ApprovalRequest, ApprovalSubject, Decision, Policy, Profile, RiskTag,
    StepAction, Tier,
};

use super::{AuditLogLine, LiveApprovalItem, PolicySummary};

pub(super) fn approval_request_to_item(
    req: ApprovalRequest,
    socket_path: PathBuf,
) -> LiveApprovalItem {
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

pub(super) fn summarize_ai_event(event: &AiEvent) -> (String, String, &'static str) {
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

pub(super) fn format_audit_entry(entry: AuditEntry) -> AuditLogLine {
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

pub(super) fn policy_summary(name: &str, pol: &Policy) -> PolicySummary {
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

pub(super) fn client_display_label(client: Client) -> &'static str {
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

pub(super) fn tier_short(tier: Tier) -> &'static str {
    match tier {
        Tier::InClient => "T1 In-Client",
        Tier::OutOfBand => "T2 Out-of-Band",
        Tier::TwoPerson => "T3 Two-Person",
    }
}

pub(super) fn risk_tag_label(tag: RiskTag) -> &'static str {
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
