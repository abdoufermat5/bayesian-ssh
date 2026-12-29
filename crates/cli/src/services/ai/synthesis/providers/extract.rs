//! Response extraction, secret-scrubbed HTTP error formatting, and JSON recovery helpers.

use anyhow::{Context, Result, bail};
use serde_json::Value;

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
