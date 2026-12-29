//! Provider presets, URL normalization, response extraction, and JSON recovery for BYOK LLM calls.

use anyhow::{Context, Result, bail};
use genai::adapter::AdapterKind;
use serde_json::Value;

/// Built-in LLM provider presets shown in Settings and CLI helpers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LlmProviderPreset {
    Offline,
    Ollama,
    LmStudio,
    OpenAi,
    Anthropic,
    OpenRouter,
    Gemini,
    Groq,
    DeepSeek,
    Custom,
}

impl LlmProviderPreset {
    pub const ALL: [Self; 10] = [
        Self::Offline,
        Self::Ollama,
        Self::LmStudio,
        Self::OpenAi,
        Self::Anthropic,
        Self::OpenRouter,
        Self::Gemini,
        Self::Groq,
        Self::DeepSeek,
        Self::Custom,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Offline => "Offline",
            Self::Ollama => "Ollama",
            Self::LmStudio => "LM Studio",
            Self::OpenAi => "OpenAI",
            Self::Anthropic => "Anthropic",
            Self::OpenRouter => "OpenRouter",
            Self::Gemini => "Gemini",
            Self::Groq => "Groq",
            Self::DeepSeek => "DeepSeek",
            Self::Custom => "Custom",
        }
    }

    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Offline => "offline",
            Self::Ollama => "ollama",
            Self::LmStudio => "lmstudio",
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
            Self::OpenRouter => "openrouter",
            Self::Gemini => "gemini",
            Self::Groq => "groq",
            Self::DeepSeek => "deepseek",
            Self::Custom => "custom",
        }
    }

    #[must_use]
    pub const fn default_endpoint(self) -> &'static str {
        match self {
            Self::Offline => "",
            Self::Ollama => "http://127.0.0.1:11434",
            Self::LmStudio => "http://127.0.0.1:1234/v1",
            Self::OpenAi => "https://api.openai.com/v1",
            Self::Anthropic => "https://api.anthropic.com/v1",
            Self::OpenRouter => "https://openrouter.ai/api/v1",
            Self::Gemini => "https://generativelanguage.googleapis.com/v1beta/openai",
            Self::Groq => "https://api.groq.com/openai/v1",
            Self::DeepSeek => "https://api.deepseek.com/v1",
            Self::Custom => "http://127.0.0.1:1234/v1",
        }
    }

    #[must_use]
    pub const fn default_model(self) -> &'static str {
        match self {
            Self::Offline => "",
            Self::Ollama => "llama3.2",
            Self::LmStudio => "local-model",
            Self::OpenAi => "gpt-4o-mini",
            Self::Anthropic => "claude-sonnet-4-5",
            Self::OpenRouter => "anthropic/claude-sonnet-4.5",
            Self::Gemini => "gemini-2.5-flash",
            Self::Groq => "llama-3.3-70b-versatile",
            Self::DeepSeek => "deepseek-chat",
            Self::Custom => "local-model",
        }
    }

    #[must_use]
    pub const fn default_env_var(self) -> &'static str {
        match self {
            Self::Offline | Self::Ollama | Self::LmStudio => "",
            Self::OpenAi => "OPENAI_API_KEY",
            Self::Anthropic => "ANTHROPIC_API_KEY",
            Self::OpenRouter => "OPENROUTER_API_KEY",
            Self::Gemini => "GEMINI_API_KEY",
            Self::Groq => "GROQ_API_KEY",
            Self::DeepSeek => "DEEPSEEK_API_KEY",
            Self::Custom => "",
        }
    }

    #[must_use]
    pub const fn needs_api_key_field(self) -> bool {
        !matches!(self, Self::Offline | Self::Ollama | Self::LmStudio)
    }

    #[must_use]
    pub const fn is_anthropic(self) -> bool {
        matches!(self, Self::Anthropic)
    }

    /// Infer the closest preset for a persisted endpoint URL.
    #[must_use]
    pub fn infer_from_endpoint(endpoint: &str, is_anthropic: bool) -> Self {
        if is_anthropic {
            return Self::Anthropic;
        }
        let lower = endpoint.to_ascii_lowercase();
        if lower.contains("openrouter.ai") {
            Self::OpenRouter
        } else if lower.contains("generativelanguage.googleapis.com") {
            Self::Gemini
        } else if lower.contains("api.groq.com") {
            Self::Groq
        } else if lower.contains("api.deepseek.com") {
            Self::DeepSeek
        } else if lower.contains("api.openai.com") {
            Self::OpenAi
        } else if lower.contains("127.0.0.1:11434")
            || lower.contains("localhost:11434")
            || lower.contains(":11434")
        {
            Self::Ollama
        } else if lower.contains(":1234") || lower.contains("lmstudio") {
            Self::LmStudio
        } else {
            Self::Custom
        }
    }
}

/// Optional generation parameters for a completion request.
#[derive(Debug, Clone, Copy, Default)]
pub struct CompletionOptions {
    /// Sampling temperature; omitted automatically for reasoning models that reject it.
    pub temperature: Option<f32>,
    /// Maximum tokens requested from the provider.
    pub max_tokens: Option<u32>,
    /// Hint to the provider to emit strict JSON (e.g. Ollama `format: "json"`).
    pub json_mode: bool,
}

/// Validate that an endpoint URL uses `http://` or `https://` and includes a host.
pub fn validate_endpoint_url(endpoint: &str) -> Result<()> {
    let trimmed = endpoint.trim();
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .ok_or_else(|| {
            anyhow::anyhow!("endpoint URL '{trimmed}' must start with http:// or https://")
        })?;
    let host_part = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host_part.trim().is_empty() {
        bail!("endpoint URL '{trimmed}' is missing a hostname");
    }
    Ok(())
}

fn split_base_and_query(endpoint: &str) -> (&str, Option<&str>) {
    let trimmed = endpoint.trim();
    if let Some((base, query)) = trimmed.split_once('?') {
        (base.trim_end_matches('/'), Some(query))
    } else {
        (trimmed.trim_end_matches('/'), None)
    }
}

fn append_query(path: String, query: Option<&str>) -> String {
    match query {
        Some(q) if !q.is_empty() => format!("{path}?{q}"),
        _ => path,
    }
}

fn has_versioned_api_suffix(base: &str) -> bool {
    let lower = base.to_ascii_lowercase();
    let path = lower
        .split_once("://")
        .map(|(_, rest)| rest.split_once('/').map(|(_, p)| p).unwrap_or(""))
        .unwrap_or(&lower);
    let last = path.rsplit('/').next().unwrap_or("");
    // Covers `/v1`, `/v2`, `/v4`, `/v1beta`, `/v1beta/openai`, `/openai/v1`, `/api/v1`.
    last == "openai"
        || path.ends_with("/v1")
        || path == "v1"
        || (last.starts_with('v')
            && last.len() >= 2
            && last.as_bytes()[1].is_ascii_digit()
            && last[1..].chars().all(|c| c.is_ascii_alphanumeric()))
}

/// Normalize an OpenAI-compatible base URL (or full endpoint) to a chat completions URL.
pub fn normalize_openai_chat_url(endpoint: &str) -> Result<String> {
    validate_endpoint_url(endpoint)?;
    let (base, query) = split_base_and_query(endpoint);
    let url = if base.ends_with("/chat/completions") {
        base.to_string()
    } else if has_versioned_api_suffix(base) {
        format!("{base}/chat/completions")
    } else {
        format!("{base}/v1/chat/completions")
    };
    Ok(append_query(url, query))
}

/// Normalize an OpenAI-compatible base URL to its `/models` listing URL.
pub fn normalize_openai_models_url(endpoint: &str) -> Result<String> {
    validate_endpoint_url(endpoint)?;
    let (base, query) = split_base_and_query(endpoint);
    let stripped = base
        .strip_suffix("/chat/completions")
        .map(|s| s.trim_end_matches('/'))
        .unwrap_or(base);
    let url = if has_versioned_api_suffix(stripped) {
        format!("{stripped}/models")
    } else {
        format!("{stripped}/v1/models")
    };
    Ok(append_query(url, query))
}

/// Normalize an Anthropic base URL (or full endpoint) to a messages URL.
pub fn normalize_anthropic_messages_url(endpoint: &str) -> Result<String> {
    validate_endpoint_url(endpoint)?;
    let (base, query) = split_base_and_query(endpoint);
    let url = if base.ends_with("/messages") {
        base.to_string()
    } else if has_versioned_api_suffix(base) {
        format!("{base}/messages")
    } else {
        format!("{base}/v1/messages")
    };
    Ok(append_query(url, query))
}

/// Normalize an Ollama endpoint to `/api/chat` (preserving `/api/generate` if explicitly given).
pub fn normalize_ollama_url(endpoint: &str) -> Result<(String, bool)> {
    validate_endpoint_url(endpoint)?;
    let (base, query) = split_base_and_query(endpoint);
    if base.ends_with("/api/generate") {
        return Ok((append_query(base.to_string(), query), true));
    }
    let url = if base.ends_with("/api/chat") {
        base.to_string()
    } else {
        format!("{base}/api/chat")
    };
    Ok((append_query(url, query), false))
}

/// Pick the best `genai` [`AdapterKind`] for an `OpenAiCompatible` endpoint URL.
#[must_use]
pub fn infer_openai_compatible_adapter(endpoint: &str) -> AdapterKind {
    let lower = endpoint.trim().to_ascii_lowercase();
    if lower.contains("openrouter.ai") {
        AdapterKind::OpenRouter
    } else if lower.contains("generativelanguage.googleapis.com") {
        AdapterKind::Gemini
    } else if lower.contains("api.groq.com") {
        AdapterKind::Groq
    } else if lower.contains("api.deepseek.com") {
        AdapterKind::DeepSeek
    } else {
        AdapterKind::OpenAI
    }
}

/// Normalize a user-configured endpoint URL into the trailing-slash base URL expected
/// by `genai 0.7`'s [`AdapterKind`] implementations.
///
/// # Errors
/// Returns an error if `endpoint` is not a valid `http://` or `https://` URL with a host.
pub fn genai_base_url(endpoint: &str, adapter: AdapterKind) -> Result<String> {
    validate_endpoint_url(endpoint)?;
    let (base, query) = split_base_and_query(endpoint);

    let normalized = match adapter {
        AdapterKind::Ollama | AdapterKind::OllamaCloud => {
            let stripped = base
                .strip_suffix("/api/chat")
                .or_else(|| base.strip_suffix("/api/generate"))
                .or_else(|| base.strip_suffix("/api/tags"))
                .or_else(|| base.strip_suffix("/v1"))
                .unwrap_or(base)
                .trim_end_matches('/');
            format!("{stripped}/")
        }
        AdapterKind::Anthropic => {
            let stripped = base
                .strip_suffix("/messages")
                .unwrap_or(base)
                .trim_end_matches('/');
            if has_versioned_api_suffix(stripped) {
                format!("{stripped}/")
            } else {
                format!("{stripped}/v1/")
            }
        }
        AdapterKind::Gemini => {
            let stripped = base
                .strip_suffix("/chat/completions")
                .unwrap_or(base)
                .trim_end_matches('/');
            let stripped = stripped
                .strip_suffix("/openai")
                .unwrap_or(stripped)
                .trim_end_matches('/');
            if has_versioned_api_suffix(stripped) {
                format!("{stripped}/")
            } else {
                format!("{stripped}/v1beta/")
            }
        }
        _ => {
            // OpenAI, OpenRouter, Groq, DeepSeek, LM Studio, and other OpenAI-compatible adapters.
            let stripped = base
                .strip_suffix("/chat/completions")
                .unwrap_or(base)
                .trim_end_matches('/');
            if has_versioned_api_suffix(stripped) {
                format!("{stripped}/")
            } else {
                format!("{stripped}/v1/")
            }
        }
    };

    let final_url = append_query(normalized, query);
    reqwest::Url::parse(&final_url)
        .with_context(|| format!("invalid provider endpoint URL '{endpoint}'"))?;
    Ok(final_url)
}

/// Returns `true` for local provider endpoints (Ollama `:11434` and LM Studio `:1234`)
/// that do not require an API key.
#[must_use]
pub fn is_local_no_key_endpoint(endpoint: &str) -> bool {
    let lower = endpoint.trim().to_ascii_lowercase();
    let host_port = lower
        .strip_prefix("http://")
        .or_else(|| lower.strip_prefix("https://"))
        .unwrap_or(&lower)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("");
    host_port.ends_with(":11434") || host_port.ends_with(":1234") || lower.contains("lmstudio")
}

/// Returns `true` for reasoning model families that reject explicit `temperature`.
#[must_use]
pub fn is_reasoning_model(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    let short = lower.rsplit('/').next().unwrap_or(&lower);
    short.starts_with("o1")
        || short.starts_with("o3")
        || short.starts_with("o4")
        || short.starts_with("gpt-5")
        || short.contains("thinking")
        || short.starts_with("deepseek-r1")
}

/// Returns `true` when the endpoint targets Azure OpenAI (uses `api-key` header instead of Bearer).
#[must_use]
pub fn is_azure_openai_endpoint(endpoint: &str) -> bool {
    endpoint.to_ascii_lowercase().contains(".openai.azure.com")
}

/// Returns `true` when the endpoint targets OpenRouter.
#[must_use]
pub fn is_openrouter_endpoint(endpoint: &str) -> bool {
    endpoint.to_ascii_lowercase().contains("openrouter.ai")
}

/// Extract assistant text from an OpenAI-compatible chat completion JSON payload.
///
/// Supports both plain string `content` and multimodal content-part arrays.
pub fn extract_openai_text(json: &Value) -> Result<String> {
    let content = json
        .pointer("/choices/0/message/content")
        .context("OpenAI-compatible response missing choices[0].message.content")?;
    if let Some(s) = content.as_str() {
        return Ok(s.to_string());
    }
    if let Some(parts) = content.as_array() {
        let joined: String = parts
            .iter()
            .filter_map(|part| {
                part.get("text")
                    .and_then(Value::as_str)
                    .or_else(|| part.as_str())
            })
            .collect::<Vec<_>>()
            .join("\n");
        if !joined.is_empty() {
            return Ok(joined);
        }
    }
    bail!("OpenAI-compatible response contained empty or unsupported content")
}

/// Extract assistant text from an Anthropic Messages API payload, skipping `thinking` blocks.
pub fn extract_anthropic_text(json: &Value) -> Result<String> {
    let blocks = json
        .get("content")
        .and_then(Value::as_array)
        .context("Anthropic response missing `content` array")?;
    let text: String = blocks
        .iter()
        .filter(|b| {
            b.get("type").and_then(Value::as_str) == Some("text") || b.get("type").is_none()
        })
        .filter_map(|b| b.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n");
    if text.trim().is_empty() {
        bail!("Anthropic response contained no text blocks");
    }
    Ok(text)
}

/// Extract assistant text from Ollama `/api/chat` or legacy `/api/generate` JSON payload.
pub fn extract_ollama_text(json: &Value) -> Result<String> {
    if let Some(s) = json.pointer("/message/content").and_then(Value::as_str) {
        return Ok(s.to_string());
    }
    if let Some(s) = json.get("response").and_then(Value::as_str) {
        return Ok(s.to_string());
    }
    bail!("Ollama response missing `message.content` or `response` field")
}

/// Build a concise, secret-scrubbed HTTP error message that surfaces provider error JSON.
#[must_use]
pub fn format_http_error(provider: &str, status: u16, body: &str, secret: Option<&str>) -> String {
    let detail = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            v.pointer("/error/message")
                .and_then(Value::as_str)
                .or_else(|| v.get("error").and_then(Value::as_str))
                .or_else(|| v.get("message").and_then(Value::as_str))
                .or_else(|| v.get("detail").and_then(Value::as_str))
                .map(ToOwned::to_owned)
        })
        .unwrap_or_else(|| body.trim().to_string());

    let mut clean = detail.replace(['\r', '\n'], " ");
    if let Some(key) = secret.filter(|k| !k.is_empty()) {
        clean = clean.replace(key, "[REDACTED]");
    }
    let truncated: String = clean.chars().take(280).collect();
    if truncated.is_empty() {
        format!("{provider} request failed with HTTP {status}")
    } else {
        format!("{provider} HTTP {status}: {truncated}")
    }
}

/// Extract the first top-level JSON object from an LLM response, tolerating markdown
/// code fences and surrounding prose.
#[must_use]
pub fn extract_json_object(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if let Some(start_fence) = trimmed.find("```") {
        let after_fence = &trimmed[start_fence + 3..];
        let body_start = after_fence
            .find('\n')
            .map(|i| i + 1)
            .unwrap_or(after_fence.len());
        let body = &after_fence[body_start..];
        let inner = body
            .find("```")
            .map(|end| &body[..end])
            .unwrap_or(body)
            .trim();
        if inner.starts_with('{') && inner.ends_with('}') {
            return Some(inner);
        }
    }

    let start = trimmed.find('{')?;
    let bytes = trimmed.as_bytes();
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;

    for (offset, &b) in bytes[start..].iter().enumerate() {
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(&trimmed[start..=start + offset]);
                }
            }
            _ => {}
        }
    }
    None
}
