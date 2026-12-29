//! Natural-language shell command synthesis (LLM + offline heuristic fallback).

use super::classify_command_risk;
use super::llm::{LlmBackend, complete_prompt_with_options};
use super::providers::{CompletionOptions, extract_json_object};
use super::redact::redact_for_llm;
use anyhow::Result;
use serde::{Deserialize, Serialize};

/// Input describing an operator's natural-language shell command request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandSynthRequest {
    pub intent: String,
    pub host_os: Option<String>,
    pub cwd: Option<String>,
}

/// Structured command synthesized by an LLM or offline heuristic fallback.
///
/// The desktop UI ALWAYS runs this through `ShellAnalyzer` + `DefaultPolicyEngine` and
/// pre-fills it without auto-executing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandSynthResult {
    pub command: String,
    pub explanation: String,
    pub risk_level: String,
    pub redactions_applied: usize,
    pub used_llm: bool,
}

/// Deterministic offline fallback for common Linux/SRE shell intents.
pub fn synthesize_command_offline(
    req: &CommandSynthRequest,
    vault_secrets: &[String],
) -> CommandSynthResult {
    let redacted = redact_for_llm(&req.intent, vault_secrets);
    let lower = redacted.text.to_ascii_lowercase();

    let (command, explanation) = if (lower.contains("port") || lower.contains("listen"))
        && (lower.contains("tcp")
            || lower.contains("open")
            || lower.contains("show")
            || lower.contains("list"))
    {
        (
            "ss -tulpn",
            "List listening TCP/UDP sockets and their owning processes.",
        )
    } else if lower.contains("disk")
        && (lower.contains("large") || lower.contains("biggest") || lower.contains("top"))
    {
        (
            "du -xhd 2 /var/log 2>/dev/null | sort -hr | head -n 20",
            "Show the 20 largest directories under /var/log on the same filesystem.",
        )
    } else if lower.contains("disk") || lower.contains("space") || lower.contains("df") {
        (
            "df -hT",
            "Display mounted filesystems with human-readable usage and types.",
        )
    } else if lower.contains("memory") || lower.contains("ram") || lower.contains("oom") {
        (
            "free -h && ps aux --sort=-%mem | head -n 15",
            "Inspect memory summary and top 15 memory-consuming processes.",
        )
    } else if lower.contains("cpu") || lower.contains("load") || lower.contains("process") {
        (
            "uptime && ps aux --sort=-%cpu | head -n 15",
            "Inspect system load averages and top 15 CPU-consuming processes.",
        )
    } else if lower.contains("failed")
        && (lower.contains("service") || lower.contains("unit") || lower.contains("systemd"))
    {
        (
            "systemctl --failed --no-pager",
            "List all failed systemd units without paging.",
        )
    } else if lower.contains("docker") || lower.contains("container") {
        (
            "docker ps --format 'table {{.Names}}\\t{{.Status}}\\t{{.Ports}}'",
            "List running Docker containers with status and exposed ports.",
        )
    } else if lower.contains("log") || lower.contains("journal") {
        (
            "journalctl -p err -n 50 --no-pager",
            "Show the latest 50 error-level systemd journal entries.",
        )
    } else if lower.contains("cert") || lower.contains("tls") || lower.contains("ssl") {
        (
            "openssl s_client -connect 127.0.0.1:443 -servername localhost </dev/null 2>/dev/null | openssl x509 -noout -dates -subject",
            "Inspect TLS certificate subject and expiration dates on localhost:443.",
        )
    } else {
        (
            "uname -a && uptime && df -h /",
            "Offline heuristics did not match a specific command; configure an Ollama or BYOK LLM provider in Settings for arbitrary intent synthesis.",
        )
    };

    let risk_level = classify_command_risk(command).to_string();
    CommandSynthResult {
        command: command.to_string(),
        explanation: explanation.to_string(),
        risk_level,
        redactions_applied: redacted.total_redactions(),
        used_llm: false,
    }
}

/// Synthesize a single safe shell command from natural language using `backend`,
/// falling back cleanly to [`synthesize_command_offline`] when no backend is set.
pub async fn synthesize_shell_command(
    backend: Option<&LlmBackend>,
    req: &CommandSynthRequest,
    vault_secrets: &[String],
) -> Result<CommandSynthResult> {
    let Some(backend) = backend else {
        return Ok(synthesize_command_offline(req, vault_secrets));
    };

    let intent_redacted = redact_for_llm(&req.intent, vault_secrets);
    let mut redactions_applied = intent_redacted.total_redactions();
    let cwd = req.cwd.as_deref().map(|v| {
        let r = redact_for_llm(v, vault_secrets);
        redactions_applied += r.total_redactions();
        r.text
    });
    let host_os = req.host_os.as_deref().unwrap_or("linux");

    let system = "You are a cautious senior Linux SRE assistant. Translate the operator's request \
                  into a SINGLE concise, POSIX/bash shell command. Prefer read-only inspection when \
                  ambiguous. Respond ONLY with a JSON object containing keys `command` (single-line \
                  string without newlines), `explanation` (1 short sentence), and `risk_level` \
                  (\"low\"|\"medium\"|\"high\"). Never include secrets.";
    let prompt = format!(
        "Operator intent: {}\nHost OS: {}\nWorking directory: {}",
        intent_redacted.text,
        host_os,
        cwd.as_deref().unwrap_or("unknown"),
    );

    let raw = complete_prompt_with_options(
        backend,
        system,
        &prompt,
        CompletionOptions {
            temperature: Some(0.1),
            max_tokens: Some(512),
            json_mode: true,
        },
    )
    .await?;

    if let Some(json_str) = extract_json_object(&raw)
        && let Ok(parsed) = serde_json::from_str::<serde_json::Value>(json_str)
        && let Some(cmd) = parsed.get("command").and_then(|v| v.as_str())
    {
        let single_line = cmd.replace(['\r', '\n'], " ").trim().to_string();
        if !single_line.is_empty() {
            let explanation = parsed
                .get("explanation")
                .and_then(|v| v.as_str())
                .unwrap_or("Synthesized by configured LLM provider.")
                .to_string();
            let risk_level = parsed
                .get("risk_level")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| classify_command_risk(&single_line).to_string());
            return Ok(CommandSynthResult {
                command: single_line,
                explanation,
                risk_level,
                redactions_applied,
                used_llm: true,
            });
        }
    }

    let mut fallback = synthesize_command_offline(req, vault_secrets);
    fallback.redactions_applied = redactions_applied;
    Ok(fallback)
}
