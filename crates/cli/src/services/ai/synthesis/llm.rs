//! LLM/MCP backend router and natural-language shell command synthesis.

use super::redact::redact_for_llm;
use super::{classify_command_risk, strip_code_fences};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

const LLM_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const ANTHROPIC_API_VERSION: &str = "2023-06-01";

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
