//! `bssh ai explain`.

use crate::cli::parser_ai::AiArgsExplain;
use crate::config::AppConfig;
use crate::services::SshService;
use crate::services::ai::analyzer::ShellAnalyzer;
use crate::services::ai::effects::{Verb, effects};
use crate::services::ai::policy::{self, DefaultPolicyEngine};
use crate::services::ai::store::AiStore;
use crate::services::ai::types::{
    Analysis, Analyzer, Decision, Enforcement, HostFacts, PolicyEngine, RiskTag, SimpleCommand,
    Tier, ToolCall, ToolName,
};
use crate::services::ai::ui::{self, Glyph, Style, Tone, Verdict};
use anyhow::Result;
use std::sync::Arc;

/// Explain how the policy decides one command.
///
/// # Errors
/// Returns an error when the analyzer output cannot be serialized.
pub async fn execute(args: AiArgsExplain, config: AppConfig) -> Result<()> {
    let command = command_string(&args.command);
    let analyzer = ShellAnalyzer::new();

    if args.json {
        let analysis = analyzer.analyze(&command);
        println!("{}", serde_json::to_string_pretty(&analysis)?);
        return Ok(());
    }

    let facts = host_facts(&config, args.host.as_deref()).await?;
    let (_, report) = explain_report(
        &Style::terminal(),
        &analyzer,
        ExplainRequest {
            command: &command,
            policy_name: &args.policy,
            host: args.host.as_ref().map(|_| facts.name.as_str()),
            host_tags: &facts.tags,
        },
        |analysis| decide(&config, &args.policy, &facts, &command, analysis),
    );
    print!("{report}");
    Ok(())
}

/// The command as the analyzer sees it: one argument stays verbatim (it was
/// quoted on the command line), several are joined with single spaces.
pub(crate) fn command_string(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [one] => one.clone(),
        _ => parts.join(" "),
    }
}

/// The command and policy context of one explanation.
pub(crate) struct ExplainRequest<'a> {
    /// The command as the analyzer sees it.
    pub(crate) command: &'a str,
    /// Policy the decision came from.
    pub(crate) policy_name: &'a str,
    /// Host the command is for, if any.
    pub(crate) host: Option<&'a str>,
    /// That host's tags, already filtered for trust.
    pub(crate) host_tags: &'a [String],
}

/// Render the analysis and the decision. Any decision failure is shown as an
/// unavailable policy instead of failing the command.
pub(crate) fn explain_report(
    style: &Style,
    analyzer: &dyn Analyzer,
    request: ExplainRequest<'_>,
    decide: impl FnOnce(&Analysis) -> Result<Decision>,
) -> (Analysis, String) {
    let ExplainRequest {
        command,
        policy_name,
        host,
        host_tags,
    } = request;
    let analysis = analyzer.analyze(command);
    let text = match decide(&analysis) {
        Ok(decision) => render_explain(
            style,
            &analysis,
            &PolicySection::Resolved {
                name: policy_name,
                host,
                host_tags,
                decision: &decision,
            },
        ),
        Err(error) => {
            let error = error.to_string();
            render_explain(
                style,
                &analysis,
                &PolicySection::Unavailable { error: &error },
            )
        }
    };
    (analysis, text)
}

/// The decision part of the report.
pub(crate) enum PolicySection<'a> {
    Resolved {
        name: &'a str,
        host: Option<&'a str>,
        host_tags: &'a [String],
        decision: &'a Decision,
    },
    Unavailable {
        error: &'a str,
    },
}

/// Human-readable explain output: verdict line, policy reason, and parsed commands.
pub(crate) fn render_explain(
    style: &Style,
    analysis: &Analysis,
    policy: &PolicySection<'_>,
) -> String {
    let mut out = String::new();

    let (verdict_str, plain_sentence) = match policy {
        PolicySection::Resolved { decision, .. } => match decision {
            Decision::Allow { .. } => (style.verdict(Verdict::Allow), "runs without asking"),
            Decision::Deny { .. } => (style.verdict(Verdict::Deny), "nobody is asked"),
            Decision::Ask { tier, .. } => {
                let sentence = match tier {
                    Tier::InClient => "a person approves it, in the client",
                    Tier::OutOfBand => "a person approves it, outside the agent",
                    Tier::TwoPerson => "two people approve it, outside the agent",
                };
                (style.verdict(Verdict::Ask), sentence)
            }
        },
        PolicySection::Unavailable { .. } => (
            if style.color {
                style.paint(
                    Tone::Bad,
                    &format!("{} unavailable", style.glyph(Glyph::Bad)),
                )
            } else {
                "[unavailable]".to_string()
            },
            "policy unavailable",
        ),
    };
    let left = format!("{verdict_str}  {plain_sentence}");

    let right = match policy {
        PolicySection::Resolved {
            name,
            host,
            host_tags,
            ..
        } => {
            let host_part = match host {
                Some(h) if !h.is_empty() => {
                    if host_tags.is_empty() {
                        h.to_string()
                    } else {
                        format!("{h} ({})", host_tags.join(", "))
                    }
                }
                _ => String::new(),
            };
            let policy_part = format!("policy {name}");
            if host_part.is_empty() {
                policy_part
            } else {
                style.facts(&[&host_part, &policy_part])
            }
        }
        PolicySection::Unavailable { .. } => String::new(),
    };

    let term_width = ui::width();
    let left_w = ui::display_width(&left);
    let right_w = ui::display_width(&right);
    if right_w > 0 && left_w + 2 + right_w <= term_width {
        let spaces = term_width - left_w - right_w;
        out.push_str(&format!("{left}{}{right}\n", " ".repeat(spaces)));
    } else if right_w > 0 {
        out.push_str(&format!("{left}  {right}\n"));
    } else {
        out.push_str(&format!("{left}\n"));
    }

    match policy {
        PolicySection::Resolved { decision, .. } => {
            let reason = decision_reason(decision);
            if !reason.is_empty() {
                out.push_str(&format!("       {}\n", style.paint(Tone::Dim, reason)));
            }
        }
        PolicySection::Unavailable { error } => {
            out.push_str(&format!("       {}\n", style.paint(Tone::Dim, error)));
        }
    }

    if analysis.commands.is_empty() {
        out.push('\n');
        if let Some(reason) = &analysis.unknown_reason {
            out.push_str(&format!(
                "  The analyzer could not parse the command: {reason}\n"
            ));
        } else {
            out.push_str("  The analyzer could not parse the command\n");
        }
        return out;
    }

    out.push('\n');

    struct CmdRow<'a> {
        idx: String,
        cmd: String,
        verb: &'static str,
        risks: String,
        rule: Option<&'a str>,
    }

    let max_idx_w = analysis.commands.len().to_string().len().max(1);
    let mut rows = Vec::with_capacity(analysis.commands.len());
    for (i, simple) in analysis.commands.iter().enumerate() {
        let idx = format!("  {:>width$}  ", i + 1, width = max_idx_w);
        let cmd = simple_command_string(simple);
        let verb = command_verb(simple);
        let risks = style.risks(&simple.tags);
        rows.push(CmdRow {
            idx,
            cmd,
            verb,
            risks,
            rule: simple.rule.as_deref(),
        });
    }

    let idx_col_w = max_idx_w + 4;
    let max_verb_w = rows
        .iter()
        .map(|r| ui::display_width(r.verb))
        .max()
        .unwrap_or(0);
    let max_risks_w = rows
        .iter()
        .map(|r| ui::display_width(&r.risks))
        .max()
        .unwrap_or(0);
    let has_rules = rows.iter().any(|r| r.rule.is_some());
    let max_rule_w = if has_rules {
        rows.iter()
            .filter_map(|r| r.rule)
            .map(|rule| ui::display_width(&format!("rule {rule}")))
            .max()
            .unwrap_or(0)
    } else {
        0
    };

    let fixed_overhead = idx_col_w
        + 3
        + max_verb_w
        + (if max_risks_w > 0 { 3 + max_risks_w } else { 0 })
        + (if has_rules { 3 + max_rule_w } else { 0 });
    let max_cmd_len = term_width.saturating_sub(fixed_overhead).max(20);

    let max_cmd_w = rows
        .iter()
        .map(|r| ui::display_width(&ui::truncate(&r.cmd, max_cmd_len)))
        .max()
        .unwrap_or(0);

    for r in &rows {
        let cmd_truncated = ui::truncate(&r.cmd, max_cmd_len);
        let cmd_padded = ui::pad(&cmd_truncated, max_cmd_w);
        let verb_padded = ui::pad(r.verb, max_verb_w);

        if has_rules {
            let risks_padded = ui::pad(&r.risks, max_risks_w);
            if let Some(rule) = r.rule {
                let rule_str = style.paint(Tone::Dim, &format!("rule {rule}"));
                out.push_str(&format!(
                    "{}{cmd_padded}   {verb_padded}   {risks_padded}   {rule_str}\n",
                    r.idx
                ));
            } else {
                out.push_str(&format!(
                    "{}{cmd_padded}   {verb_padded}   {risks_padded}\n",
                    r.idx
                ));
            }
        } else if max_risks_w > 0 {
            out.push_str(&format!(
                "{}{cmd_padded}   {verb_padded}   {}\n",
                r.idx, r.risks
            ));
        } else {
            out.push_str(&format!("{}{cmd_padded}   {verb_padded}\n", r.idx));
        }
    }

    if let Some(reason) = &analysis.unknown_reason {
        out.push_str(&format!(
            "\n  The analyzer could not parse the full command: {reason}\n"
        ));
    }

    out
}

fn simple_command_string(simple: &SimpleCommand) -> String {
    let mut parts = Vec::new();
    for w in &simple.wrappers {
        parts.push(w.as_str());
    }
    parts.push(&simple.program);
    for a in &simple.args {
        parts.push(a.as_str());
    }
    parts.join(" ")
}

fn command_verb(simple: &SimpleCommand) -> &'static str {
    let single_analysis = Analysis {
        commands: vec![simple.clone()],
        tags: simple.tags.clone(),
        unknown_reason: None,
    };
    let eff = effects(&single_analysis);
    if let Some(item) = eff.items.first() {
        item.verb.word()
    } else if simple.tags.contains(&RiskTag::Read) && !simple.tags.contains(&RiskTag::Write) {
        "reads"
    } else {
        Verb::Runs.word()
    }
}
pub(crate) fn decision_reason(decision: &Decision) -> &str {
    match decision {
        Decision::Allow { reason } | Decision::Ask { reason, .. } | Decision::Deny { reason } => {
            reason
        }
    }
}

pub(crate) fn tool_call(command: &str, host: &HostFacts, analysis: &Analysis) -> ToolCall {
    ToolCall {
        run_id: "explain".to_string(),
        call_id: "explain-1".to_string(),
        tool: if analysis.is_read_only() {
            ToolName::RunReadonly
        } else {
            ToolName::Run
        },
        host: if host.name.is_empty() {
            None
        } else {
            Some(host.name.clone())
        },
        command: Some(command.to_string()),
        path: None,
        args: serde_json::Value::Null,
    }
}

fn decide(
    config: &AppConfig,
    policy_name: &str,
    host: &HostFacts,
    command: &str,
    analysis: &Analysis,
) -> Result<Decision> {
    let policy = policy::resolve(config, policy_name)?;
    let store = AiStore::open(config)?;
    let engine = DefaultPolicyEngine::new(Arc::new(store));
    let call = tool_call(command, host, analysis);
    Ok(engine.decide(&policy, &call, Some(analysis), host))
}

async fn host_facts(config: &AppConfig, name: Option<&str>) -> Result<HostFacts> {
    let Some(name) = name else {
        return Ok(HostFacts::default());
    };
    let service = SshService::new(config.clone())?;
    let connection =
        crate::cli::utils::resolve_connection(&service, name, "use", true, config).await?;
    let source = crate::services::ai::source_name(config, &connection);
    Ok(policy::connection_facts(
        &connection,
        source.as_deref(),
        &config.ai.trusted_tag_sources,
        Enforcement::default(),
    ))
}

#[cfg(test)]
#[cfg(test)]
#[path = "explain_tests.rs"]
mod tests;
