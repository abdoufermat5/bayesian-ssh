//! LLM/MCP backend router, connectivity probe, and model discovery backed by `genai`.

mod client;
#[cfg(test)]
mod tests;

pub(super) use client::{
    complete_local_mcp, format_genai_error, genai_client, resolve_genai_target,
};
pub use client::{
    complete_prompt, complete_prompt_with_options, complete_prompt_with_store, list_llm_models,
    test_llm_backend,
};

use super::providers::{LlmProviderPreset, is_azure_openai_endpoint};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

pub(super) const LLM_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_PROFILE_SLUG_LEN: usize = 24;
const FNV1A_64_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_64_PRIME: u64 = 0x0000_0100_0000_01b3;
pub(super) const OPENROUTER_REFERER: &str = "https://github.com/abdoufermat5/bayesian-ssh";
pub(super) const OPENROUTER_TITLE: &str = "Bayesian SSH";

/// Hybrid LLM / MCP routing configuration.
///
/// `api_key_env` holds either a keyring/vault sentinel (`"secret:<id>"`), an
/// environment variable name (`"OPENAI_API_KEY"` or `"env:OPENAI_API_KEY"`),
/// or an empty string for unauthenticated local OpenAI-compatible servers.
/// Raw API keys are never stored in configuration or logged.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "provider", rename_all = "snake_case")]
pub enum LlmBackend {
    /// Zero-cloud local MCP elicitation/prompt handler over a Unix socket.
    LocalMcp { socket_path: PathBuf },
    /// Local or self-hosted Ollama HTTP server (`POST /api/chat`).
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

/// Saved BYOK or local LLM provider profile for instant model and provider switching.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmProfile {
    pub id: String,
    pub label: String,
    pub backend: LlmBackend,
    /// Optional pinned or fetched model names for instant in-chat switching.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
}

impl LlmBackend {
    /// Returns the configured model name for HTTP backends, if non-empty.
    #[must_use]
    pub fn backend_model(&self) -> Option<&str> {
        match self {
            Self::LocalMcp { .. } => None,
            Self::Ollama { model, .. }
            | Self::OpenAiCompatible { model, .. }
            | Self::Anthropic { model, .. } => {
                let trimmed = model.trim();
                (!trimmed.is_empty()).then_some(trimmed)
            }
        }
    }

    /// Returns the configured endpoint URL for HTTP backends, if non-empty.
    #[must_use]
    pub fn backend_endpoint(&self) -> Option<&str> {
        match self {
            Self::LocalMcp { .. } => None,
            Self::Ollama { endpoint, .. }
            | Self::OpenAiCompatible { endpoint, .. }
            | Self::Anthropic { endpoint, .. } => {
                let trimmed = endpoint.trim();
                (!trimmed.is_empty()).then_some(trimmed)
            }
        }
    }

    /// Returns a copy of this backend with its model replaced by `model`.
    #[must_use]
    pub fn with_model(&self, model: &str) -> Self {
        let model = model.trim().to_string();
        match self {
            Self::LocalMcp { socket_path } => Self::LocalMcp {
                socket_path: socket_path.clone(),
            },
            Self::Ollama { endpoint, .. } => Self::Ollama {
                endpoint: endpoint.clone(),
                model,
            },
            Self::OpenAiCompatible {
                endpoint,
                api_key_env,
                ..
            } => Self::OpenAiCompatible {
                endpoint: endpoint.clone(),
                model,
                api_key_env: api_key_env.clone(),
            },
            Self::Anthropic {
                endpoint,
                api_key_env,
                ..
            } => Self::Anthropic {
                endpoint: endpoint.clone(),
                model,
                api_key_env: api_key_env.clone(),
            },
        }
    }
}

fn fnv1a_64_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(FNV1A_64_PRIME);
    }
    hash
}

/// Builds a deterministic, config/UI-safe profile identifier (`<slug>-<8-hex-hash>`).
#[must_use]
pub fn make_profile_id(label: &str, endpoint: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in label.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !slug.is_empty() && !prev_dash {
            slug.push('-');
            prev_dash = true;
        }
        if slug.len() >= MAX_PROFILE_SLUG_LEN {
            break;
        }
    }
    let slug = slug.trim_matches('-');
    let slug = if slug.is_empty() { "profile" } else { slug };

    let norm_label = label.trim().to_ascii_lowercase();
    let norm_endpoint = endpoint.trim().trim_end_matches('/').to_ascii_lowercase();
    let mut hash = fnv1a_64_update(FNV1A_64_OFFSET_BASIS, norm_label.as_bytes());
    hash = fnv1a_64_update(hash, &[0]);
    hash = fnv1a_64_update(hash, norm_endpoint.as_bytes());
    let short_hash = ((hash ^ (hash >> 32)) & 0xffff_ffff) as u32;

    format!("{slug}-{short_hash:08x}")
}

/// Returns a concise human-readable label for a configured [`LlmBackend`].
#[must_use]
pub fn backend_display_label(backend: &LlmBackend) -> String {
    let provider = match backend {
        LlmBackend::LocalMcp { .. } => return "Local MCP".to_string(),
        LlmBackend::Ollama { .. } => LlmProviderPreset::Ollama.label(),
        LlmBackend::Anthropic { .. } => LlmProviderPreset::Anthropic.label(),
        LlmBackend::OpenAiCompatible { endpoint, .. } => {
            if is_azure_openai_endpoint(endpoint) {
                "Azure OpenAI"
            } else {
                LlmProviderPreset::infer_from_endpoint(endpoint, false).label()
            }
        }
    };

    match backend.backend_model() {
        Some(model) => format!("{provider} · {model}"),
        None => provider.to_string(),
    }
}
