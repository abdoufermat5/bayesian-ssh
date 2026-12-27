//! Local-first, BYOK, and MCP AI synthesis & replay-to-runbook engine.
//!
//! Layers on top of [`SecretRedactor`] with additional hypervisor/infrastructure
//! patterns so zero raw credentials ever leave the host in any LLM or MCP prompt.

use crate::services::ai::redact::SecretRedactor;
use crate::services::ai::types::{RedactRules, Redaction, Redactor};
use anyhow::{Context, Result, bail};
use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

const LLM_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const ANTHROPIC_API_VERSION: &str = "2023-06-01";
const MAX_OUTPUT_CONTEXT_CHARS: usize = 8_000;
const MARKER_PREFIX: &str = "«redacted:";

// ------------------------------------------------------------ secret redaction

/// Output of [`redact_for_llm`], combining core [`SecretRedactor`] findings with
/// hypervisor/infrastructure pre-dispatch redactions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedactedPayload {
    pub text: String,
    pub redactions: Vec<Redaction>,
    pub extra_redactions: usize,
}

impl RedactedPayload {
    /// Total number of secret matches removed across both redaction stages.
    pub fn total_redactions(&self) -> usize {
        self.redactions.iter().map(|r| r.count).sum()
    }
}

struct ExtraPatterns {
    pve_api_token: Option<Regex>,
    vmware_session: Option<Regex>,
    jwt_extended: Option<Regex>,
    db_url_credentials: Option<Regex>,
}

static EXTRA_PATTERNS: LazyLock<ExtraPatterns> = LazyLock::new(|| {
    ExtraPatterns {
    // Sweeps full Proxmox API tokens (`user@realm!id=uuid`), including partial
    // markers left when the core `key_value` rule catches only the first `=`.
    pve_api_token: Regex::new(
        r#"(?i)(?P<pre>\bPVEAPIToken\s*[:=]\s*)(?P<value>[^\s"'`,;]+)"#,
    )
    .ok(),
    vmware_session: Regex::new(
        r#"(?i)(?P<pre>\bvmware-api-session-id\s*[:=]\s*)(?P<q>["']?)(?P<value>[^\s"'`,;]+)(?P<postq>["']?)"#,
    )
    .ok(),
    // Catches 2-part or non-`eyJ`-payload JWTs missed by the stricter core rule.
    jwt_extended: Regex::new(r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}(?:\.[A-Za-z0-9_-]{4,})?")
        .ok(),
    // Catches empty-user URLs such as `redis://:password@host` as well as standard DB URLs.
    db_url_credentials: Regex::new(
        r"(?i)\b(?P<scheme>postgres(?:ql)?|mysql|mariadb|redis(?:s)?)://(?P<user>[^\s:/@]*):(?P<pass>[^\s@/]{1,256})@",
    )
    .ok(),
}
});

/// Redact `text` with [`SecretRedactor`] followed by hypervisor/infra patterns.
///
/// Idempotent: applying this function a second time changes nothing and reports
/// zero additional redactions.
pub fn redact_for_llm(text: &str, vault_secrets: &[String]) -> RedactedPayload {
    let rules = RedactRules {
        vault_secrets: true,
        patterns: "default".into(),
    };
    let core = SecretRedactor::new(vault_secrets.to_vec(), &rules);
    let (core_text, core_redactions) = core.redact(text);

    let mut counts: BTreeMap<String, usize> = core_redactions
        .into_iter()
        .map(|r| (r.kind, r.count))
        .collect();
    let mut extra_redactions = 0usize;
    let mut out = Cow::Owned(core_text);
    let patterns = &*EXTRA_PATTERNS;

    if let Some(re) = patterns.pve_api_token.as_ref() {
        let marker = "«redacted:pve-api-token»";
        out = Cow::Owned(
            re.replace_all(&out, |caps: &Captures<'_>| {
                if &caps["value"] == marker {
                    return caps[0].to_string();
                }
                extra_redactions += 1;
                *counts.entry("pve-api-token".into()).or_insert(0) += 1;
                format!("{}{marker}", &caps["pre"])
            })
            .into_owned(),
        );
    }

    if let Some(re) = patterns.vmware_session.as_ref() {
        let marker = "«redacted:vmware-session-id»";
        out = Cow::Owned(
            re.replace_all(&out, |caps: &Captures<'_>| {
                if caps["value"].starts_with(MARKER_PREFIX) {
                    return caps[0].to_string();
                }
                extra_redactions += 1;
                *counts.entry("vmware-session-id".into()).or_insert(0) += 1;
                format!("{}{}{marker}{}", &caps["pre"], &caps["q"], &caps["postq"])
            })
            .into_owned(),
        );
    }

    if let Some(re) = patterns.db_url_credentials.as_ref() {
        let marker = "«redacted:db-url-credentials»";
        out = Cow::Owned(
            re.replace_all(&out, |caps: &Captures<'_>| {
                if caps["pass"].starts_with(MARKER_PREFIX) {
                    return caps[0].to_string();
                }
                extra_redactions += 1;
                *counts.entry("db-url-credentials".into()).or_insert(0) += 1;
                format!("{}://{}:{marker}@", &caps["scheme"], &caps["user"])
            })
            .into_owned(),
        );
    }

    if let Some(re) = patterns.jwt_extended.as_ref() {
        let marker = "«redacted:jwt»";
        out = Cow::Owned(
            re.replace_all(&out, |_caps: &Captures<'_>| {
                extra_redactions += 1;
                *counts.entry("jwt".into()).or_insert(0) += 1;
                marker.to_string()
            })
            .into_owned(),
        );
    }

    let redactions = counts
        .into_iter()
        .map(|(kind, count)| Redaction { kind, count })
        .collect();

    RedactedPayload {
        text: out.into_owned(),
        redactions,
        extra_redactions,
    }
}

// ------------------------------------------------------------ provider router

/// Hybrid LLM / MCP routing configuration.
///
/// API keys are referenced strictly by environment variable name and are never
/// stored in configuration or logged.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "provider", rename_all = "snake_case")]
pub enum LlmBackend {
    /// Zero-cloud local MCP elicitation/prompt handler over a Unix socket.
    LocalMcp { socket_path: PathBuf },
    /// Local or self-hosted Ollama HTTP server (`POST /api/generate`).
    Ollama { endpoint: String, model: String },
    /// OpenAI-compatible chat completions API; reads bearer key from `api_key_env`.
    OpenAiCompatible {
        endpoint: String,
        model: String,
        api_key_env: String,
    },
    /// Anthropic Messages API; reads API key from `api_key_env`.
    Anthropic {
        endpoint: String,
        model: String,
        api_key_env: String,
    },
}

impl fmt::Debug for LlmBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LocalMcp { socket_path } => f
                .debug_struct("LocalMcp")
                .field("socket_path", socket_path)
                .finish(),
            Self::Ollama { endpoint, model } => f
                .debug_struct("Ollama")
                .field("endpoint", endpoint)
                .field("model", model)
                .finish(),
            Self::OpenAiCompatible {
                endpoint,
                model,
                api_key_env,
            } => f
                .debug_struct("OpenAiCompatible")
                .field("endpoint", endpoint)
                .field("model", model)
                .field("api_key_env", api_key_env)
                .field("api_key", &"<env-var-ref>")
                .finish(),
            Self::Anthropic {
                endpoint,
                model,
                api_key_env,
            } => f
                .debug_struct("Anthropic")
                .field("endpoint", endpoint)
                .field("model", model)
                .field("api_key_env", api_key_env)
                .field("api_key", &"<env-var-ref>")
                .finish(),
        }
    }
}

fn build_http_client() -> Result<reqwest::Client> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .timeout(LLM_REQUEST_TIMEOUT)
        .build()
        .context("building LLM HTTP client")
}

fn read_api_key_env(env_name: &str) -> Result<String> {
    let trimmed = env_name.trim();
    if trimmed.is_empty() {
        bail!("LLM API key environment variable name is empty");
    }
    let val = std::env::var(trimmed)
        .with_context(|| format!("missing API key in environment variable {trimmed}"))?;
    if val.trim().is_empty() {
        bail!("environment variable {trimmed} is empty");
    }
    Ok(val)
}

/// Dispatch an already-redacted `(system_prompt, user_prompt)` to `backend`.
pub async fn complete_prompt(
    backend: &LlmBackend,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<String> {
    match backend {
        LlmBackend::LocalMcp { socket_path } => {
            let mut stream = UnixStream::connect(socket_path).await.with_context(|| {
                format!("connecting to local MCP socket {}", socket_path.display())
            })?;
            let request = serde_json::json!({
                "type": "synthesis",
                "system": system_prompt,
                "prompt": user_prompt,
            });
            let mut line = serde_json::to_vec(&request)?;
            line.push(b'\n');
            stream.write_all(&line).await?;
            stream.shutdown().await?;

            let mut buf = Vec::new();
            stream.read_to_end(&mut buf).await?;
            let resp: serde_json::Value =
                serde_json::from_slice(&buf).context("parsing local MCP synthesis response")?;
            if let Some(err) = resp.get("error").and_then(|v| v.as_str()) {
                bail!("local MCP synthesis failed: {err}");
            }
            resp.get("text")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .context("local MCP response missing `text` field")
        }
        LlmBackend::Ollama { endpoint, model } => {
            let client = build_http_client()?;
            let url = format!("{}/api/generate", endpoint.trim_end_matches('/'));
            let body = serde_json::json!({
                "model": model,
                "system": system_prompt,
                "prompt": user_prompt,
                "stream": false,
            });
            let resp = client
                .post(&url)
                .json(&body)
                .send()
                .await
                .with_context(|| format!("sending request to Ollama at {url}"))?;
            if !resp.status().is_success() {
                bail!("Ollama request failed with HTTP {}", resp.status());
            }
            let json: serde_json::Value = resp.json().await.context("parsing Ollama JSON")?;
            json.get("response")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .context("Ollama response missing `response` field")
        }
        LlmBackend::OpenAiCompatible {
            endpoint,
            model,
            api_key_env,
        } => {
            let api_key = read_api_key_env(api_key_env)?;
            let client = build_http_client()?;
            let base = endpoint.trim_end_matches('/');
            let url = if base.ends_with("/v1") {
                format!("{base}/chat/completions")
            } else {
                format!("{base}/v1/chat/completions")
            };
            let body = serde_json::json!({
                "model": model,
                "messages": [
                    { "role": "system", "content": system_prompt },
                    { "role": "user", "content": user_prompt },
                ],
                "temperature": 0.1,
            });
            let resp = client
                .post(&url)
                .bearer_auth(api_key)
                .json(&body)
                .send()
                .await
                .with_context(|| format!("sending request to OpenAI-compatible API at {url}"))?;
            if !resp.status().is_success() {
                bail!(
                    "OpenAI-compatible API request failed with HTTP {}",
                    resp.status()
                );
            }
            let json: serde_json::Value = resp
                .json()
                .await
                .context("parsing OpenAI-compatible JSON")?;
            json.pointer("/choices/0/message/content")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .context("OpenAI-compatible response missing choices[0].message.content")
        }
        LlmBackend::Anthropic {
            endpoint,
            model,
            api_key_env,
        } => {
            let api_key = read_api_key_env(api_key_env)?;
            let client = build_http_client()?;
            let base = endpoint.trim_end_matches('/');
            let url = if base.ends_with("/v1") {
                format!("{base}/messages")
            } else {
                format!("{base}/v1/messages")
            };
            let body = serde_json::json!({
                "model": model,
                "max_tokens": 1024,
                "system": system_prompt,
                "messages": [
                    { "role": "user", "content": user_prompt },
                ],
            });
            let resp = client
                .post(&url)
                .header("x-api-key", api_key)
                .header("anthropic-version", ANTHROPIC_API_VERSION)
                .json(&body)
                .send()
                .await
                .with_context(|| format!("sending request to Anthropic API at {url}"))?;
            if !resp.status().is_success() {
                bail!("Anthropic API request failed with HTTP {}", resp.status());
            }
            let json: serde_json::Value = resp.json().await.context("parsing Anthropic JSON")?;
            json.pointer("/content/0/text")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .context("Anthropic response missing content[0].text")
        }
    }
}

// ------------------------------------------------ 1-click OSC 133 diagnosis

/// Input describing a failed command captured from OSC 133 shell integration.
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
    let raw = complete_prompt(backend, system, &prompt).await?;

    let cleaned = strip_code_fences(&raw);
    if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(cleaned)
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
        });
    }

    let fallback = diagnose_offline_heuristics(req, vault_secrets);
    Ok(ErrorDiagnosisResult {
        root_cause: fallback.root_cause,
        explanation: raw.trim().to_string(),
        suggested_fix: fallback.suggested_fix,
        risk_level: fallback.risk_level,
        redactions_applied,
    })
}

// ------------------------------------------------ natural-language command synthesis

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

/// Lightweight connectivity probe for a configured [`LlmBackend`].
pub async fn test_llm_backend(backend: &LlmBackend) -> Result<String> {
    let reply = complete_prompt(
        backend,
        "You are a concise health-check responder. Reply with the single word OK.",
        "Ping",
    )
    .await?;
    let trimmed = reply.trim();
    if trimmed.is_empty() {
        bail!("LLM provider returned an empty response");
    }
    Ok(trimmed.chars().take(48).collect())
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

    let raw = complete_prompt(backend, system, &prompt).await?;
    let cleaned = strip_code_fences(&raw);
    if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(cleaned)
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

// ------------------------------------ asciicast v2 -> Markdown runbook engine

/// Metadata header line from an asciicast v2 `.cast` recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CastMetadata {
    pub version: u8,
    pub width: u16,
    pub height: u16,
    pub timestamp: Option<i64>,
    pub title: Option<String>,
}

/// Event stream type in an asciicast v2 recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CastEventKind {
    Output,
    Input,
    Other(String),
}

/// A single timestamped event line from an asciicast v2 recording.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CastEvent {
    pub timestamp: f64,
    pub kind: CastEventKind,
    pub data: String,
}

/// Parsed asciicast v2 recording.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsciicastRecording {
    pub header: CastMetadata,
    pub events: Vec<CastEvent>,
}

/// Reusable command snippet extracted from a session recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedSnippet {
    pub name: String,
    pub command: String,
    pub description: String,
    pub risk: String,
}

/// Generated Markdown runbook plus extracted snippets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SynthesizedRunbook {
    pub title: String,
    pub markdown: String,
    pub snippets: Vec<ExtractedSnippet>,
    pub redactions_applied: usize,
}

/// Parse an asciicast v2 document (JSON header line + `[time, kind, data]` lines).
pub fn parse_asciicast_v2(input: &str) -> Result<AsciicastRecording> {
    let mut lines = input
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty());

    let Some((header_idx, header_line)) = lines.next() else {
        bail!("asciicast input is empty");
    };
    let header_val: serde_json::Value = serde_json::from_str(header_line)
        .with_context(|| format!("invalid asciicast header JSON on line {}", header_idx + 1))?;

    let version = header_val
        .get("version")
        .and_then(|v| v.as_u64())
        .context("asciicast header missing integer `version`")?;
    if version != 2 {
        bail!("unsupported asciicast version {version}; expected 2");
    }

    let width = header_val
        .get("width")
        .and_then(|v| v.as_u64())
        .unwrap_or(80)
        .min(u16::MAX as u64) as u16;
    let height = header_val
        .get("height")
        .and_then(|v| v.as_u64())
        .unwrap_or(24)
        .min(u16::MAX as u64) as u16;
    let timestamp = header_val.get("timestamp").and_then(|v| v.as_i64());
    let title = header_val
        .get("title")
        .and_then(|v| v.as_str())
        .map(str::to_string);

    let mut events = Vec::new();
    for (idx, line) in lines {
        let arr: serde_json::Value = serde_json::from_str(line)
            .with_context(|| format!("invalid asciicast event JSON on line {}", idx + 1))?;
        let Some(items) = arr.as_array() else {
            bail!("asciicast event on line {} is not a JSON array", idx + 1);
        };
        if items.len() != 3 {
            bail!(
                "asciicast event on line {} must have 3 elements, found {}",
                idx + 1,
                items.len()
            );
        }
        let ts = items[0]
            .as_f64()
            .with_context(|| format!("invalid timestamp on line {}", idx + 1))?;
        let kind = match items[1].as_str() {
            Some("o") => CastEventKind::Output,
            Some("i") => CastEventKind::Input,
            Some(other) => CastEventKind::Other(other.to_string()),
            None => bail!("invalid event kind on line {}", idx + 1),
        };
        let data = items[2]
            .as_str()
            .with_context(|| format!("invalid event payload string on line {}", idx + 1))?
            .to_string();
        events.push(CastEvent {
            timestamp: ts,
            kind,
            data,
        });
    }

    Ok(AsciicastRecording {
        header: CastMetadata {
            version: 2,
            width,
            height,
            timestamp,
            title,
        },
        events,
    })
}

/// Strip ANSI CSI, OSC, DCS/APC/PM/SOS escape sequences and control characters.
pub fn strip_ansi_escapes(input: &str) -> String {
    #[derive(Clone, Copy)]
    enum State {
        Normal,
        Esc,
        Csi,
        Osc,
        OscEsc,
        StrSeq,
        StrSeqEsc,
    }

    let mut state = State::Normal;
    let mut out = String::with_capacity(input.len());
    let mut last_was_cr = false;

    for ch in input.chars() {
        match state {
            State::Normal => match ch {
                '\x1b' => {
                    last_was_cr = false;
                    state = State::Esc;
                }
                '\r' => {
                    last_was_cr = true;
                    out.push('\n');
                }
                '\n' => {
                    if !last_was_cr {
                        out.push('\n');
                    }
                    last_was_cr = false;
                }
                '\t' => {
                    last_was_cr = false;
                    out.push('\t');
                }
                c if c < '\x20' || c == '\x7f' => {
                    last_was_cr = false;
                }
                c => {
                    last_was_cr = false;
                    out.push(c);
                }
            },
            State::Esc => match ch {
                '[' => state = State::Csi,
                ']' => state = State::Osc,
                'P' | '_' | '^' | 'X' => state = State::StrSeq,
                _ => state = State::Normal,
            },
            State::Csi => match ch {
                '\x1b' => state = State::Esc,
                '\x40'..='\x7e' => state = State::Normal,
                _ => {}
            },
            State::Osc => match ch {
                '\x07' => state = State::Normal,
                '\x1b' => state = State::OscEsc,
                _ => {}
            },
            State::OscEsc => match ch {
                '\\' | '\x07' => state = State::Normal,
                '\x1b' => state = State::OscEsc,
                '[' => state = State::Csi,
                ']' => state = State::Osc,
                _ => state = State::Normal,
            },
            State::StrSeq => {
                if ch == '\x1b' {
                    state = State::StrSeqEsc;
                }
            }
            State::StrSeqEsc => match ch {
                '\\' => state = State::Normal,
                '\x1b' => state = State::StrSeqEsc,
                _ => state = State::StrSeq,
            },
        }
    }

    out
}

/// Generate a deterministic redacted Markdown runbook and snippets without an LLM.
pub fn synthesize_runbook_offline(
    recording: &AsciicastRecording,
    vault_secrets: &[String],
) -> SynthesizedRunbook {
    let raw_title = recording
        .header
        .title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Recorded Session");
    let title_redacted = redact_for_llm(raw_title, vault_secrets);
    let mut redactions_applied = title_redacted.total_redactions();

    let (commands, cmd_redactions) = extract_command_steps(recording, vault_secrets);
    redactions_applied += cmd_redactions;

    let mut markdown = String::new();
    markdown.push_str(&format!("# Runbook: {}\n\n", title_redacted.text));
    markdown.push_str("## Prerequisites\n");
    markdown.push_str("- SSH access to the target host\n");
    markdown.push_str("- Confirm required permissions before running elevated commands\n");
    if redactions_applied > 0 {
        markdown.push_str(&format!(
            "- Provide required secrets externally ({redactions_applied} value(s) redacted during synthesis)\n"
        ));
    }
    markdown.push('\n');

    markdown.push_str("## Step-by-Step Commands\n");
    let mut snippets = Vec::with_capacity(commands.len());
    if commands.is_empty() {
        markdown.push_str("_No interactive commands were detected in this recording._\n\n");
    } else {
        for (i, cmd) in commands.iter().enumerate() {
            let risk = classify_command_risk(cmd).to_string();
            let description = format!("Step {} extracted from session replay", i + 1);
            let name = build_snippet_name(i + 1, cmd);

            markdown.push_str(&format!("{}. **{}** (risk: `{risk}`)\n", i + 1, name));
            markdown.push_str("```sh\n");
            markdown.push_str(cmd);
            markdown.push_str("\n```\n");

            snippets.push(ExtractedSnippet {
                name,
                command: cmd.clone(),
                description,
                risk,
            });
        }
        markdown.push('\n');
    }

    markdown.push_str("## Verification\n");
    markdown.push_str("- Verify each command exits with status `0`.\n");
    markdown.push_str("- Confirm target service health and logs after applying changes.\n");

    SynthesizedRunbook {
        title: title_redacted.text,
        markdown,
        snippets,
        redactions_applied,
    }
}

/// Synthesize a Markdown runbook using `backend` after full secret redaction.
pub async fn synthesize_runbook_with_llm(
    backend: &LlmBackend,
    recording: &AsciicastRecording,
    vault_secrets: &[String],
) -> Result<SynthesizedRunbook> {
    let baseline = synthesize_runbook_offline(recording, vault_secrets);

    let mut raw_output = String::new();
    for event in &recording.events {
        if event.kind == CastEventKind::Output {
            raw_output.push_str(&event.data);
        }
    }
    let stripped = strip_ansi_escapes(&raw_output);
    let redacted_output = redact_for_llm(&stripped, vault_secrets);
    let output_tail = truncate_tail_chars(&redacted_output.text, MAX_OUTPUT_CONTEXT_CHARS);

    let system = "You are a technical writer turning redacted terminal session replays into \
                  concise Markdown runbooks. Include `# Runbook: <title>`, `## Prerequisites`, \
                  `## Step-by-Step Commands`, and `## Verification`. Never expose secrets.";
    let prompt = format!(
        "Title: {}\n\nExtracted commands:\n{}\n\nRedacted terminal output:\n```\n{}\n```",
        baseline.title,
        if baseline.snippets.is_empty() {
            "(none)".to_string()
        } else {
            baseline
                .snippets
                .iter()
                .enumerate()
                .map(|(i, s)| format!("{}. {}", i + 1, s.command))
                .collect::<Vec<_>>()
                .join("\n")
        },
        output_tail,
    );

    let markdown = complete_prompt(backend, system, &prompt).await?;
    Ok(SynthesizedRunbook {
        title: baseline.title,
        markdown: markdown.trim().to_string(),
        snippets: baseline.snippets,
        redactions_applied: baseline.redactions_applied + redacted_output.total_redactions(),
    })
}

fn extract_command_steps(
    recording: &AsciicastRecording,
    vault_secrets: &[String],
) -> (Vec<String>, usize) {
    let mut commands = Vec::new();
    let mut redactions = 0usize;

    // 1. Prefer explicit input ("i") events when present.
    let mut current = String::new();
    for event in &recording.events {
        if event.kind != CastEventKind::Input {
            continue;
        }
        for ch in event.data.chars() {
            match ch {
                '\r' | '\n' => {
                    let trimmed = current.trim();
                    if !trimmed.is_empty() {
                        let r = redact_for_llm(trimmed, vault_secrets);
                        redactions += r.total_redactions();
                        push_dedup(&mut commands, r.text);
                    }
                    current.clear();
                }
                '\x7f' | '\x08' => {
                    current.pop();
                }
                c if c >= ' ' || c == '\t' => current.push(c),
                _ => {}
            }
        }
    }
    if !current.trim().is_empty() {
        let r = redact_for_llm(current.trim(), vault_secrets);
        redactions += r.total_redactions();
        push_dedup(&mut commands, r.text);
    }

    if !commands.is_empty() {
        return (commands, redactions);
    }

    // 2. Fallback: extract prompt-prefixed commands from ANSI-stripped output.
    let mut combined_output = String::new();
    for event in &recording.events {
        if event.kind == CastEventKind::Output {
            combined_output.push_str(&event.data);
        }
    }
    let clean = strip_ansi_escapes(&combined_output);
    for line in clean.lines() {
        if let Some(cmd) = extract_prompt_command(line) {
            let r = redact_for_llm(cmd, vault_secrets);
            redactions += r.total_redactions();
            push_dedup(&mut commands, r.text);
        }
    }

    (commands, redactions)
}

fn extract_prompt_command(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    for marker in ["$ ", "# "] {
        if let Some(pos) = trimmed.find(marker) {
            let candidate = trimmed[pos + marker.len()..].trim();
            if !candidate.is_empty() && !candidate.starts_with(marker.trim()) {
                return Some(candidate);
            }
        }
    }
    None
}

fn push_dedup(out: &mut Vec<String>, cmd: String) {
    if out.last().map(String::as_str) != Some(cmd.as_str()) {
        out.push(cmd);
    }
}

fn build_snippet_name(step: usize, command: &str) -> String {
    let prog = command
        .split_whitespace()
        .find(|tok| *tok != "sudo" && !tok.contains('='))
        .unwrap_or("command");
    let clean: String = prog
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let label = if clean.is_empty() { "command" } else { &clean };
    format!("step-{step}-{label}")
}

fn classify_command_risk(cmd: &str) -> &'static str {
    let lower = cmd.to_ascii_lowercase();
    let high_markers = [
        "rm -rf",
        "mkfs",
        "dd ",
        "shutdown",
        "reboot",
        "drop table",
        "drop database",
        "iptables -f",
        "chmod 777",
    ];
    if high_markers.iter().any(|m| lower.contains(m)) {
        return "high";
    }
    let medium_markers = [
        "systemctl",
        "service ",
        "apt ",
        "apt-get ",
        "yum ",
        "dnf ",
        "docker ",
        "podman ",
        "kubectl ",
        "chmod ",
        "chown ",
        "mv ",
        "cp ",
        "tee ",
        "sed -i",
        "sudo ",
    ];
    if medium_markers.iter().any(|m| lower.contains(m)) {
        return "medium";
    }
    "low"
}

fn strip_code_fences(raw: &str) -> &str {
    let trimmed = raw.trim();
    let Some(rest) = trimmed.strip_prefix("```") else {
        return trimmed;
    };
    let after_lang = rest.find('\n').map(|i| &rest[i + 1..]).unwrap_or(rest);
    after_lang.strip_suffix("```").unwrap_or(after_lang).trim()
}

fn truncate_tail_chars(text: &str, max_chars: usize) -> &str {
    let count = text.chars().count();
    if count <= max_chars {
        return text;
    }
    let skip = count - max_chars;
    let byte_idx = text
        .char_indices()
        .nth(skip)
        .map(|(idx, _)| idx)
        .unwrap_or(0);
    &text[byte_idx..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_for_llm_scrubs_hypervisor_jwt_aws_and_private_keys() {
        let sample = concat!(
            "PVEAPIToken=root@pam!bssh=11111111-2222-3333-4444-555555555555\n",
            "vmware-api-session-id: abcdef0123456789deadbeef\n",
            "jwt=eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.signature1234\n",
            "aws=AKIAIOSFODNN7EXAMPLE\n",
            "db=postgres://admin:s3cr3tPass@db.internal:5432/prod\n",
            "cache=redis://:redisSecret@127.0.0.1:6379/0\n",
            "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjE=\n-----END OPENSSH PRIVATE KEY-----\n",
        );

        let first = redact_for_llm(sample, &[]);
        assert!(!first.text.contains("555555555555"));
        assert!(!first.text.contains("abcdef0123456789deadbeef"));
        assert!(!first.text.contains("signature1234"));
        assert!(!first.text.contains("AKIAIOSFODNN7EXAMPLE"));
        assert!(!first.text.contains("s3cr3tPass"));
        assert!(!first.text.contains("redisSecret"));
        assert!(!first.text.contains("b3BlbnNzaC1rZXktdjE="));
        assert!(first.total_redactions() >= 7);
        assert!(first.extra_redactions >= 2);

        // Idempotent second pass.
        let second = redact_for_llm(&first.text, &[]);
        assert_eq!(second.text, first.text);
        assert_eq!(second.total_redactions(), 0);
        assert_eq!(second.extra_redactions, 0);
    }

    #[test]
    fn llm_backend_debug_never_exposes_key_material() {
        let backend = LlmBackend::OpenAiCompatible {
            endpoint: "https://api.example.com".into(),
            model: "gpt-4o-mini".into(),
            api_key_env: "OPENAI_API_KEY".into(),
        };
        let dbg = format!("{backend:?}");
        assert!(dbg.contains("OPENAI_API_KEY"));
        assert!(dbg.contains("<env-var-ref>"));
    }

    #[test]
    fn synthesize_command_offline_maps_common_sre_intents_and_redacts_secrets() {
        let ports = synthesize_command_offline(
            &CommandSynthRequest {
                intent: "show listening tcp ports".into(),
                host_os: Some("linux".into()),
                cwd: None,
            },
            &[],
        );
        assert_eq!(ports.command, "ss -tulpn");
        assert!(!ports.used_llm);

        let with_secret = synthesize_command_offline(
            &CommandSynthRequest {
                intent: "check disk space using AKIAIOSFODNN7EXAMPLE".into(),
                host_os: None,
                cwd: None,
            },
            &[],
        );
        assert_eq!(with_secret.command, "df -hT");
        assert!(with_secret.redactions_applied >= 1);
    }

    #[test]
    fn build_diagnosis_prompt_redacts_all_fields() {
        let req = ErrorDiagnosisRequest {
            command: "curl -H 'vmware-api-session-id: deadbeef12345678' https://vcenter".into(),
            exit_code: 22,
            cwd: Some("/srv/vault-secret-dir".into()),
            host_os: Some("Debian 12".into()),
            host_kind: Some("proxmox".into()),
            output_tail: "PVEAPIToken=root@pam!ci=aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".into(),
        };
        let (prompt, count) = build_diagnosis_prompt(&req, &["vault-secret-dir".into()]);
        assert!(!prompt.contains("deadbeef12345678"));
        assert!(!prompt.contains("vault-secret-dir"));
        assert!(!prompt.contains("eeeeeeeeeeee"));
        assert!(count >= 3);
    }

    #[test]
    fn offline_heuristics_classify_common_errors() {
        let cases = [
            (
                "cat /etc/shadow",
                1,
                "Permission denied",
                "Permission denied",
            ),
            (
                "nginx -g 'daemon off;'",
                1,
                "bind() failed (98: Address already in use)",
                "Port already in use",
            ),
            (
                "systemctl restart app",
                1,
                "Failed to start app.service",
                "systemd unit failed",
            ),
            ("apt upgrade", 100, "No space left on device", "Disk full"),
            (
                "curl https://bad.invalid",
                6,
                "Could not resolve host: bad.invalid",
                "DNS resolution failed",
            ),
            ("cargo build", 137, "Killed", "OOM killed"),
            (
                "curl http://127.0.0.1:8080",
                7,
                "Connection refused",
                "Connection refused",
            ),
            (
                "frobnicate",
                127,
                "bash: frobnicate: command not found",
                "Command not found",
            ),
        ];

        for (cmd, exit_code, output, expected_root) in cases {
            let req = ErrorDiagnosisRequest {
                command: cmd.into(),
                exit_code,
                cwd: None,
                host_os: Some("Linux".into()),
                host_kind: Some("ssh".into()),
                output_tail: output.into(),
            };
            let res = diagnose_offline_heuristics(&req, &[]);
            assert_eq!(res.root_cause, expected_root, "failed for output: {output}");
            assert!(res.suggested_fix.is_some());
        }
    }

    #[test]
    fn parses_asciicast_v2_and_synthesizes_redacted_runbook() {
        let cast = concat!(
            r#"{"version":2,"width":120,"height":30,"timestamp":1700000000,"title":"Deploy API"}"#,
            "\n",
            r#"[0.1,"o","\u001b]7;file://web01/srv/app\u0007\u001b[32mops@web01:~$ \u001b[0m"]"#,
            "\n",
            r#"[0.5,"i","sudo systemctl restart api\r"]"#,
            "\n",
            r#"[1.0,"i","export DB_URL=postgres://app:topSecretPw@db:5432/app\r"]"#,
            "\n",
            r#"[1.2,"o","active\r\n"]"#,
            "\n",
        );

        let recording = parse_asciicast_v2(cast).unwrap();
        assert_eq!(recording.header.version, 2);
        assert_eq!(recording.header.width, 120);
        assert_eq!(recording.header.title.as_deref(), Some("Deploy API"));
        assert_eq!(recording.events.len(), 4);

        let runbook = synthesize_runbook_offline(&recording, &[]);
        assert!(runbook.markdown.contains("# Runbook: Deploy API"));
        assert!(runbook.markdown.contains("## Prerequisites"));
        assert!(runbook.markdown.contains("## Step-by-Step Commands"));
        assert!(runbook.markdown.contains("## Verification"));
        assert!(!runbook.markdown.contains("topSecretPw"));
        assert!(runbook.redactions_applied >= 1);
        assert_eq!(runbook.snippets.len(), 2);
        assert_eq!(runbook.snippets[0].risk, "medium");
        assert!(
            runbook.snippets[0]
                .command
                .contains("systemctl restart api")
        );
    }

    #[test]
    fn parse_asciicast_rejects_invalid_version() {
        let bad = r#"{"version":1,"width":80,"height":24}"#;
        assert!(parse_asciicast_v2(bad).is_err());
    }

    #[test]
    fn strip_ansi_removes_csi_and_osc_sequences() {
        let input = "\x1b]7;file://h/tmp\x07\x1b[1;31merror\x1b[0m: boom\r\n\x1b]133;D;1\x1b\\";
        assert_eq!(strip_ansi_escapes(input), "error: boom\n");
    }
}
