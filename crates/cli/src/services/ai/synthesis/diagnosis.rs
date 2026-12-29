//! One-click OSC 133 command error diagnosis (offline heuristics + LLM).

use super::llm::{LlmBackend, complete_prompt_with_options};
use super::providers::{CompletionOptions, extract_json_object};
use super::redact::redact_for_llm;
use super::{MAX_OUTPUT_CONTEXT_CHARS, truncate_tail_chars};
use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorDiagnosisRequest {
    pub command: String,
    pub exit_code: i32,
    pub cwd: Option<String>,
    pub host_os: Option<String>,
    pub host_kind: Option<String>,
    pub output_tail: String,
}

/// Structured diagnosis produced by an LLM or offline heuristic fallback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorDiagnosisResult {
    pub root_cause: String,
    pub explanation: String,
    pub suggested_fix: Option<String>,
    pub risk_level: String,
    pub redactions_applied: usize,
    #[serde(default)]
    pub used_llm: bool,
}

/// Redact every field of `req` and construct a safe prompt for LLM diagnosis.
///
/// Returns `(prompt, redactions_applied)`.
pub fn build_diagnosis_prompt(
    req: &ErrorDiagnosisRequest,
    vault_secrets: &[String],
) -> (String, usize) {
    let mut redactions = 0usize;

    let cmd = redact_for_llm(&req.command, vault_secrets);
    redactions += cmd.total_redactions();

    let cwd = req.cwd.as_deref().map(|v| {
        let r = redact_for_llm(v, vault_secrets);
        redactions += r.total_redactions();
        r.text
    });
    let host_os = req.host_os.as_deref().map(|v| {
        let r = redact_for_llm(v, vault_secrets);
        redactions += r.total_redactions();
        r.text
    });
    let host_kind = req.host_kind.as_deref().map(|v| {
        let r = redact_for_llm(v, vault_secrets);
        redactions += r.total_redactions();
        r.text
    });

    let tail_raw = redact_for_llm(&req.output_tail, vault_secrets);
    redactions += tail_raw.total_redactions();
    let tail = truncate_tail_chars(&tail_raw.text, MAX_OUTPUT_CONTEXT_CHARS);

    let prompt = format!(
        "Diagnose this failed remote command and respond ONLY with a JSON object containing \
         keys `root_cause`, `explanation`, `suggested_fix` (string or null), and `risk_level` \
         (\"low\"|\"medium\"|\"high\").\n\n\
         Command: {cmd_text}\n\
         Exit code: {exit_code}\n\
         CWD: {cwd}\n\
         Host OS: {host_os}\n\
         Host kind: {host_kind}\n\
         Output tail:\n```\n{tail}\n```",
        cmd_text = cmd.text,
        exit_code = req.exit_code,
        cwd = cwd.as_deref().unwrap_or("unknown"),
        host_os = host_os.as_deref().unwrap_or("unknown"),
        host_kind = host_kind.as_deref().unwrap_or("ssh"),
    );
    (prompt, redactions)
}

/// Deterministic offline diagnosis heuristics for common infrastructure failures.
pub fn diagnose_offline_heuristics(
    req: &ErrorDiagnosisRequest,
    vault_secrets: &[String],
) -> ErrorDiagnosisResult {
    let cmd = redact_for_llm(&req.command, vault_secrets);
    let out = redact_for_llm(&req.output_tail, vault_secrets);
    let redactions_applied = cmd.total_redactions() + out.total_redactions();

    let combined = format!("{}\n{}", cmd.text, out.text).to_ascii_lowercase();

    let (root_cause, explanation, suggested_fix, risk_level) = if combined
        .contains("address already in use")
        || combined.contains("eaddrinuse")
    {
        (
            "Port already in use",
            "Another process is already bound to the requested network address or port.",
            Some("Inspect listeners with `ss -tulpn` and stop or reconfigure the conflicting service.".into()),
            "medium",
        )
    } else if combined.contains("no space left on device")
        || combined.contains("enospc")
        || combined.contains("disk quota exceeded")
    {
        (
            "Disk full",
            "The target filesystem has exhausted free blocks, inodes, or user quota.",
            Some("Check usage with `df -h` and `df -i`, then prune old logs or caches before retrying.".into()),
            "high",
        )
    } else if combined.contains("out of memory")
        || combined.contains("oom-killer")
        || combined.contains("oom killer")
        || (req.exit_code == 137 && combined.contains("killed"))
    {
        (
            "OOM killed",
            "The process was terminated with SIGKILL (exit 137), typically due to memory exhaustion.",
            Some("Check kernel logs with `dmesg -T | grep -i oom` and inspect memory limits with `free -h`.".into()),
            "high",
        )
    } else if combined.contains("permission denied")
        || combined.contains("operation not permitted")
        || combined.contains("eacces")
        || combined.contains("eperm")
        || req.exit_code == 126
    {
        (
            "Permission denied",
            "The current user lacks read, write, or execute permissions required for this operation.",
            Some("Verify file ownership/mode with `ls -la`, or re-run with appropriate privileges (`sudo`) if authorized.".into()),
            "medium",
        )
    } else if combined.contains("temporary failure in name resolution")
        || combined.contains("could not resolve host")
        || combined.contains("name or service not known")
        || combined.contains("nxdomain")
    {
        (
            "DNS resolution failed",
            "The hostname could not be resolved by the system resolver.",
            Some("Verify hostname spelling and check resolver health with `resolvectl status` or `/etc/resolv.conf`.".into()),
            "low",
        )
    } else if combined.contains("connection refused") || combined.contains("econnrefused") {
        (
            "Connection refused",
            "No service accepted connections on the target host and port, or a firewall actively rejected the packet.",
            Some("Confirm the target daemon is running and listening on the expected interface with `ss -tln`.".into()),
            "medium",
        )
    } else if combined.contains("failed to start")
        || combined.contains("failed with result")
        || (combined.contains("systemctl") && req.exit_code != 0)
        || (combined.contains("unit ") && combined.contains(" not found"))
    {
        (
            "systemd unit failed",
            "A systemd service unit failed to start, could not be found, or exited abnormally.",
            Some("Inspect unit state and logs with `systemctl status <unit>` and `journalctl -xeu <unit>`.".into()),
            "medium",
        )
    } else if req.exit_code == 127 || combined.contains("command not found") {
        (
            "Command not found",
            "The requested executable is not installed or not present in `PATH`.",
            Some(
                "Verify the binary name and `echo $PATH`, or install the required package.".into(),
            ),
            "low",
        )
    } else {
        (
            "Command failed",
            "No specific offline heuristic matched the captured output.",
            Some(format!(
                "Re-run `{}` with verbose logging enabled to inspect the underlying error (exit {}).",
                cmd.text, req.exit_code
            )),
            "medium",
        )
    };

    ErrorDiagnosisResult {
        root_cause: root_cause.to_string(),
        explanation: explanation.to_string(),
        suggested_fix,
        risk_level: risk_level.to_string(),
        redactions_applied,
        used_llm: false,
    }
}

/// Diagnose a failed command using `backend`, or fall back to offline heuristics.
pub async fn diagnose_command_error(
    backend: Option<&LlmBackend>,
    req: &ErrorDiagnosisRequest,
    vault_secrets: &[String],
) -> Result<ErrorDiagnosisResult> {
    let Some(backend) = backend else {
        return Ok(diagnose_offline_heuristics(req, vault_secrets));
    };

    let system = "You are a concise Linux and infrastructure troubleshooting assistant. \
                  Never invent credentials or repeat redacted placeholders verbatim.";
    let (prompt, redactions_applied) = build_diagnosis_prompt(req, vault_secrets);
    let raw = complete_prompt_with_options(
        backend,
        system,
        &prompt,
        CompletionOptions {
            temperature: Some(0.1),
            max_tokens: Some(1024),
            json_mode: true,
        },
    )
    .await?;

    if let Some(json_str) = extract_json_object(&raw)
        && let Ok(parsed) = serde_json::from_str::<serde_json::Value>(json_str)
        && let Some(root_cause) = parsed.get("root_cause").and_then(|v| v.as_str())
    {
        let explanation = parsed
            .get("explanation")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let suggested_fix = parsed
            .get("suggested_fix")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let risk_level = parsed
            .get("risk_level")
            .and_then(|v| v.as_str())
            .unwrap_or("medium")
            .to_string();
        return Ok(ErrorDiagnosisResult {
            root_cause: root_cause.to_string(),
            explanation,
            suggested_fix,
            risk_level,
            redactions_applied,
            used_llm: true,
        });
    }

    let fallback = diagnose_offline_heuristics(req, vault_secrets);
    Ok(ErrorDiagnosisResult {
        root_cause: fallback.root_cause,
        explanation: raw.trim().to_string(),
        suggested_fix: fallback.suggested_fix,
        risk_level: fallback.risk_level,
        redactions_applied,
        used_llm: false,
    })
}
