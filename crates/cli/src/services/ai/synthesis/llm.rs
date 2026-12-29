//! LLM/MCP backend router, connectivity probe, and model discovery backed by `genai`.

use super::providers::{
    CompletionOptions, LlmProviderPreset, format_http_error, genai_base_url,
    infer_openai_compatible_adapter, is_azure_openai_endpoint, is_openrouter_endpoint,
    is_reasoning_model, normalize_openai_chat_url, normalize_openai_models_url,
    validate_endpoint_url,
};
use super::secrets::{LlmSecretStore, resolve_api_key_spec};
use anyhow::{Context, Result, anyhow, bail};
use genai::adapter::AdapterKind;
use genai::chat::{ChatOptions, ChatRequest, ChatResponseFormat};
use genai::resolver::{AuthData, Endpoint};
use genai::{Client as GenaiClient, Headers, ModelIden, ServiceTarget};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use zeroize::Zeroizing;

pub(super) const LLM_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const HTTP_OVERALL_TIMEOUT: Duration = Duration::from_secs(300);
const DEFAULT_ANTHROPIC_MAX_TOKENS: u32 = 2048;
const MAX_ERROR_BODY_BYTES: usize = 4096;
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

pub(super) fn http_client() -> Result<&'static reqwest::Client> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client);
    }
    let _ = rustls::crypto::ring::default_provider().install_default();
    let built = reqwest::Client::builder()
        .connect_timeout(HTTP_CONNECT_TIMEOUT)
        .timeout(HTTP_OVERALL_TIMEOUT)
        .build()
        .context("building LLM HTTP client")?;
    Ok(CLIENT.get_or_init(|| built))
}

pub(super) fn genai_client() -> Result<&'static GenaiClient> {
    static GENAI_CLIENT: OnceLock<GenaiClient> = OnceLock::new();
    if let Some(client) = GENAI_CLIENT.get() {
        return Ok(client);
    }
    let reqwest_client = http_client()?.clone();
    let built = GenaiClient::builder()
        .with_reqwest(reqwest_client)
        .build()
        .context("building genai LLM client")?;
    Ok(GENAI_CLIENT.get_or_init(|| built))
}

pub(super) struct ResolvedGenaiTarget {
    pub target: ServiceTarget,
    pub chat_options: ChatOptions,
    pub provider_label: &'static str,
    pub secret_for_redaction: Option<Zeroizing<String>>,
}

fn openrouter_headers() -> Headers {
    Headers::from([
        ("HTTP-Referer", OPENROUTER_REFERER),
        ("X-Title", OPENROUTER_TITLE),
    ])
}

/// Maps an HTTP [`LlmBackend`] variant into an explicit `genai` [`ServiceTarget`] and
/// [`ChatOptions`], without relying on model-name adapter inference.
pub(super) fn resolve_genai_target(
    backend: &LlmBackend,
    opts: CompletionOptions,
    store: &LlmSecretStore,
) -> Result<ResolvedGenaiTarget> {
    match backend {
        LlmBackend::LocalMcp { .. } => {
            bail!("LocalMcp backend uses Unix socket IPC rather than genai HTTP transport")
        }
        LlmBackend::Ollama { endpoint, model } => {
            let base_url = genai_base_url(endpoint, AdapterKind::Ollama)?;
            let target = ServiceTarget {
                endpoint: Endpoint::from_owned(base_url),
                auth: AuthData::None,
                model: ModelIden::new(AdapterKind::Ollama, model.as_str()),
            };
            let mut chat_options = ChatOptions::default();
            if let Some(temp) = opts.temperature
                && !is_reasoning_model(model)
            {
                chat_options.temperature = Some(f64::from(temp));
            }
            if let Some(max_tokens) = opts.max_tokens {
                chat_options.max_tokens = Some(max_tokens);
            }
            if opts.json_mode {
                chat_options.response_format = Some(ChatResponseFormat::JsonMode);
            }
            Ok(ResolvedGenaiTarget {
                target,
                chat_options,
                provider_label: "Ollama",
                secret_for_redaction: None,
            })
        }
        LlmBackend::OpenAiCompatible {
            endpoint,
            model,
            api_key_env,
        } => {
            let api_key = resolve_api_key_spec(api_key_env, store, true)?;
            let adapter = infer_openai_compatible_adapter(endpoint);
            let base_url = genai_base_url(endpoint, adapter)?;

            let mut chat_options = ChatOptions::default();
            if let Some(temp) = opts.temperature
                && !is_reasoning_model(model)
            {
                chat_options.temperature = Some(f64::from(temp));
            }
            if let Some(max_tokens) = opts.max_tokens {
                chat_options.max_tokens = Some(max_tokens);
            }

            let auth = if is_azure_openai_endpoint(endpoint) {
                let url = normalize_openai_chat_url(endpoint)?;
                let headers = match api_key.as_ref() {
                    Some(key) => Headers::from(("api-key", key.as_str())),
                    None => Headers::default(),
                };
                AuthData::RequestOverride { url, headers }
            } else if let Some(ref key) = api_key {
                if is_openrouter_endpoint(endpoint) {
                    chat_options.extra_headers = Some(openrouter_headers());
                }
                AuthData::from_single(key.as_str())
            } else if adapter == AdapterKind::Gemini {
                bail!("Gemini requires an API key");
            } else {
                // Unauthenticated local OpenAI-compatible servers (LM Studio, vLLM, llama.cpp):
                // `genai`'s OpenAIAdapter requires a key unless `RequestOverride` is used, and
                // omitting `Authorization` avoids breaking strict local proxies.
                let url = normalize_openai_chat_url(endpoint)?;
                let headers = if is_openrouter_endpoint(endpoint) {
                    openrouter_headers()
                } else {
                    Headers::default()
                };
                AuthData::RequestOverride { url, headers }
            };

            let target = ServiceTarget {
                endpoint: Endpoint::from_owned(base_url),
                auth,
                model: ModelIden::new(adapter, model.as_str()),
            };
            Ok(ResolvedGenaiTarget {
                target,
                chat_options,
                provider_label: "OpenAI-compatible API",
                secret_for_redaction: api_key,
            })
        }
        LlmBackend::Anthropic {
            endpoint,
            model,
            api_key_env,
        } => {
            let api_key = resolve_api_key_spec(api_key_env, store, false)?
                .context("Anthropic requires an API key")?;
            let base_url = genai_base_url(endpoint, AdapterKind::Anthropic)?;
            let target = ServiceTarget {
                endpoint: Endpoint::from_owned(base_url),
                auth: AuthData::from_single(api_key.as_str()),
                model: ModelIden::new(AdapterKind::Anthropic, model.as_str()),
            };
            let mut chat_options = ChatOptions::default()
                .with_max_tokens(opts.max_tokens.unwrap_or(DEFAULT_ANTHROPIC_MAX_TOKENS));
            // Omit temperature for Anthropic reasoning/extended-thinking models; genai also
            // drops temperature automatically for models that reject sampling parameters.
            if let Some(temp) = opts.temperature
                && !is_reasoning_model(model)
            {
                chat_options.temperature = Some(f64::from(temp));
            }
            Ok(ResolvedGenaiTarget {
                target,
                chat_options,
                provider_label: "Anthropic API",
                secret_for_redaction: Some(api_key),
            })
        }
    }
}

fn scrub_secret(text: &str, secret: Option<&str>) -> String {
    match secret.filter(|k| !k.is_empty()) {
        Some(key) => text.replace(key, "[REDACTED]"),
        None => text.to_string(),
    }
}

/// Converts a `genai::Error` into a concise, secret-scrubbed `anyhow::Error`.
pub(super) fn format_genai_error(
    provider: &str,
    err: genai::Error,
    secret: Option<&str>,
) -> anyhow::Error {
    match &err {
        genai::Error::WebModelCall {
            webc_error: genai::webc::Error::ResponseFailedStatus { status, body, .. },
            ..
        }
        | genai::Error::WebAdapterCall {
            webc_error: genai::webc::Error::ResponseFailedStatus { status, body, .. },
            ..
        }
        | genai::Error::HttpError { status, body, .. }
        | genai::Error::StreamResponseNotSse { status, body, .. } => {
            anyhow!(
                "{}",
                format_http_error(provider, status.as_u16(), body, secret)
            )
        }
        genai::Error::WebStream { error, .. } => {
            if let Some(inner) = error.downcast_ref::<genai::Error>() {
                match inner {
                    genai::Error::HttpError { status, body, .. }
                    | genai::Error::StreamResponseNotSse { status, body, .. } => {
                        return anyhow!(
                            "{}",
                            format_http_error(provider, status.as_u16(), body, secret)
                        );
                    }
                    _ => {}
                }
            }
            anyhow!(
                "{provider} stream failed: {}",
                scrub_secret(&err.to_string(), secret)
            )
        }
        _ => anyhow!(
            "{provider} request failed: {}",
            scrub_secret(&err.to_string(), secret)
        ),
    }
}

pub(super) async fn complete_local_mcp(
    socket_path: &std::path::Path,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<String> {
    let mut stream = UnixStream::connect(socket_path)
        .await
        .with_context(|| format!("connecting to local MCP socket {}", socket_path.display()))?;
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

async fn read_error_body(resp: reqwest::Response) -> String {
    let bytes = resp.bytes().await.unwrap_or_default();
    let slice = &bytes[..bytes.len().min(MAX_ERROR_BODY_BYTES)];
    String::from_utf8_lossy(slice).into_owned()
}

/// Dispatch an already-redacted `(system_prompt, user_prompt)` to `backend` with defaults.
pub async fn complete_prompt(
    backend: &LlmBackend,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<String> {
    complete_prompt_with_options(
        backend,
        system_prompt,
        user_prompt,
        CompletionOptions::default(),
    )
    .await
}

/// Dispatch an already-redacted `(system_prompt, user_prompt)` with explicit generation options.
pub async fn complete_prompt_with_options(
    backend: &LlmBackend,
    system_prompt: &str,
    user_prompt: &str,
    opts: CompletionOptions,
) -> Result<String> {
    let store = LlmSecretStore::new();
    complete_prompt_with_store(backend, system_prompt, user_prompt, opts, &store).await
}

/// Dispatch an already-redacted `(system_prompt, user_prompt)` using an explicit secret store.
pub async fn complete_prompt_with_store(
    backend: &LlmBackend,
    system_prompt: &str,
    user_prompt: &str,
    opts: CompletionOptions,
    store: &LlmSecretStore,
) -> Result<String> {
    if let LlmBackend::LocalMcp { socket_path } = backend {
        return complete_local_mcp(socket_path, system_prompt, user_prompt).await;
    }

    let resolved = resolve_genai_target(backend, opts, store)?;
    let client = genai_client()?;
    let chat_req = ChatRequest::from_system(system_prompt)
        .append_message(genai::chat::ChatMessage::user(user_prompt));

    let response = tokio::time::timeout(
        LLM_REQUEST_TIMEOUT,
        client.exec_chat(resolved.target, chat_req, Some(&resolved.chat_options)),
    )
    .await
    .map_err(|_| anyhow!("{} request timed out", resolved.provider_label))?
    .map_err(|err| {
        format_genai_error(
            resolved.provider_label,
            err,
            resolved.secret_for_redaction.as_deref().map(String::as_str),
        )
    })?;

    let text = response.into_texts().join("\n");
    if text.trim().is_empty() {
        bail!(
            "{} returned an empty text response",
            resolved.provider_label
        );
    }
    Ok(text)
}

/// Lists available model IDs from an Ollama or OpenAI-compatible endpoint.
pub async fn list_llm_models(backend: &LlmBackend) -> Result<Vec<String>> {
    let store = LlmSecretStore::new();
    let client = http_client()?;
    match backend {
        LlmBackend::Ollama { endpoint, .. } => {
            validate_endpoint_url(endpoint)?;
            let base = genai_base_url(endpoint, AdapterKind::Ollama)?;
            let url = format!("{base}api/tags");
            let resp = client
                .get(&url)
                .timeout(LLM_REQUEST_TIMEOUT)
                .send()
                .await
                .with_context(|| format!("fetching Ollama models from {url}"))?;
            let status = resp.status();
            if !status.is_success() {
                let err_body = read_error_body(resp).await;
                bail!(
                    "{}",
                    format_http_error("Ollama", status.as_u16(), &err_body, None)
                );
            }
            let json: serde_json::Value = resp.json().await.context("parsing Ollama tags JSON")?;
            let mut models: Vec<String> = json
                .get("models")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|m| m.get("name").and_then(|n| n.as_str()).map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            models.sort();
            Ok(models)
        }
        LlmBackend::OpenAiCompatible {
            endpoint,
            api_key_env,
            ..
        } => {
            let api_key = resolve_api_key_spec(api_key_env, &store, true)?;
            let url = normalize_openai_models_url(endpoint)?;
            let mut req = client.get(&url).timeout(LLM_REQUEST_TIMEOUT);
            if let Some(ref key) = api_key {
                if is_azure_openai_endpoint(endpoint) {
                    req = req.header("api-key", key.as_str());
                } else {
                    req = req.bearer_auth(key.as_str());
                }
            }
            if is_openrouter_endpoint(endpoint) {
                req = req
                    .header("HTTP-Referer", OPENROUTER_REFERER)
                    .header("X-Title", OPENROUTER_TITLE);
            }
            let resp = req
                .send()
                .await
                .with_context(|| format!("fetching models from {url}"))?;
            let status = resp.status();
            if !status.is_success() {
                let err_body = read_error_body(resp).await;
                bail!(
                    "{}",
                    format_http_error(
                        "OpenAI-compatible API",
                        status.as_u16(),
                        &err_body,
                        api_key.as_deref().map(String::as_str),
                    )
                );
            }
            let json: serde_json::Value = resp.json().await.context("parsing models JSON")?;
            let mut models: Vec<String> = json
                .get("data")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|m| m.get("id").and_then(|n| n.as_str()).map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            models.sort();
            Ok(models)
        }
        LlmBackend::Anthropic { .. } | LlmBackend::LocalMcp { .. } => Ok(Vec::new()),
    }
}

/// Lightweight connectivity probe for a configured [`LlmBackend`].
pub async fn test_llm_backend(backend: &LlmBackend) -> Result<String> {
    let reply = complete_prompt_with_options(
        backend,
        "You are a concise health-check responder. Reply with the single word OK.",
        "Ping",
        CompletionOptions {
            temperature: None,
            max_tokens: Some(64),
            json_mode: false,
        },
    )
    .await?;
    let trimmed = reply.trim();
    if trimmed.is_empty() {
        bail!("LLM provider returned an empty response");
    }
    Ok(trimmed.chars().take(48).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn llm_profile_serde_roundtrip_and_empty_models_default() {
        let profile = LlmProfile {
            id: make_profile_id("DeepSeek", "https://api.deepseek.com/v1"),
            label: "DeepSeek".to_string(),
            backend: LlmBackend::OpenAiCompatible {
                endpoint: "https://api.deepseek.com/v1".to_string(),
                model: "deepseek-chat".to_string(),
                api_key_env: "DEEPSEEK_API_KEY".to_string(),
            },
            models: vec!["deepseek-chat".to_string(), "deepseek-reasoner".to_string()],
        };

        let json = serde_json::to_string(&profile).expect("serialize LlmProfile to JSON");
        let parsed: LlmProfile =
            serde_json::from_str(&json).expect("deserialize LlmProfile from JSON");
        assert_eq!(parsed, profile);

        let toml_str = toml::to_string(&profile).expect("serialize LlmProfile to TOML");
        let from_toml: LlmProfile =
            toml::from_str(&toml_str).expect("deserialize LlmProfile from TOML");
        assert_eq!(from_toml, profile);

        let empty_models = LlmProfile {
            models: Vec::new(),
            ..profile
        };
        let empty_json =
            serde_json::to_string(&empty_models).expect("serialize LlmProfile with empty models");
        assert!(
            !empty_json.contains("\"models\""),
            "empty models should be skipped during serialization: {empty_json}"
        );
        let parsed_empty: LlmProfile =
            serde_json::from_str(&empty_json).expect("deserialize LlmProfile without models field");
        assert_eq!(parsed_empty, empty_models);
    }

    #[test]
    fn backend_accessors_and_with_model() {
        let openai = LlmBackend::OpenAiCompatible {
            endpoint: "https://api.openai.com/v1".to_string(),
            model: "gpt-4o-mini".to_string(),
            api_key_env: "OPENAI_API_KEY".to_string(),
        };
        assert_eq!(openai.backend_model(), Some("gpt-4o-mini"));
        assert_eq!(openai.backend_endpoint(), Some("https://api.openai.com/v1"));

        let switched = openai.with_model(" gpt-4.1 ");
        assert_eq!(switched.backend_model(), Some("gpt-4.1"));
        assert_eq!(
            switched,
            LlmBackend::OpenAiCompatible {
                endpoint: "https://api.openai.com/v1".to_string(),
                model: "gpt-4.1".to_string(),
                api_key_env: "OPENAI_API_KEY".to_string(),
            }
        );

        let ollama = LlmBackend::Ollama {
            endpoint: "http://127.0.0.1:11434".to_string(),
            model: "llama3.2".to_string(),
        };
        assert_eq!(
            ollama.with_model("qwen2.5").backend_model(),
            Some("qwen2.5")
        );

        let anthropic = LlmBackend::Anthropic {
            endpoint: "https://api.anthropic.com/v1".to_string(),
            model: "claude-sonnet-4-5".to_string(),
            api_key_env: "ANTHROPIC_API_KEY".to_string(),
        };
        assert_eq!(
            anthropic.with_model("claude-opus-4-5").backend_model(),
            Some("claude-opus-4-5")
        );

        let mcp = LlmBackend::LocalMcp {
            socket_path: PathBuf::from("/tmp/bssh.sock"),
        };
        assert_eq!(mcp.backend_model(), None);
        assert_eq!(mcp.backend_endpoint(), None);
        assert_eq!(mcp.with_model("ignored"), mcp);
    }

    #[test]
    fn make_profile_id_is_deterministic_safe_and_distinct() {
        let id1 = make_profile_id("LM Studio", "http://127.0.0.1:1234/v1");
        let id2 = make_profile_id("LM Studio", "http://127.0.0.1:1234/v1/");
        assert_eq!(id1, id2, "trailing slash should normalize identically");
        assert!(id1.starts_with("lm-studio-"), "unexpected id: {id1}");
        assert!(
            id1.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
            "profile id must be safe for config/UI keys: {id1}"
        );

        let other_endpoint = make_profile_id("LM Studio", "http://192.168.1.50:1234/v1");
        assert_ne!(id1, other_endpoint);

        let fallback = make_profile_id("  !!!  ", "https://api.openai.com/v1");
        assert!(
            fallback.starts_with("profile-"),
            "unexpected fallback id: {fallback}"
        );
    }

    #[test]
    fn backend_display_label_formats_known_and_custom_backends() {
        assert_eq!(
            backend_display_label(&LlmBackend::OpenAiCompatible {
                endpoint: "http://127.0.0.1:1234/v1".to_string(),
                model: "qwen2.5".to_string(),
                api_key_env: String::new(),
            }),
            "LM Studio · qwen2.5"
        );
        assert_eq!(
            backend_display_label(&LlmBackend::OpenAiCompatible {
                endpoint: "https://api.deepseek.com/v1".to_string(),
                model: "deepseek-chat".to_string(),
                api_key_env: "DEEPSEEK_API_KEY".to_string(),
            }),
            "DeepSeek · deepseek-chat"
        );
        assert_eq!(
            backend_display_label(&LlmBackend::OpenAiCompatible {
                endpoint: "https://api.openai.com/v1".to_string(),
                model: "gpt-4o-mini".to_string(),
                api_key_env: "OPENAI_API_KEY".to_string(),
            }),
            "OpenAI · gpt-4o-mini"
        );
        assert_eq!(
            backend_display_label(&LlmBackend::Ollama {
                endpoint: "http://127.0.0.1:11434".to_string(),
                model: "llama3.2".to_string(),
            }),
            "Ollama · llama3.2"
        );
        assert_eq!(
            backend_display_label(&LlmBackend::LocalMcp {
                socket_path: PathBuf::from("/tmp/bssh.sock"),
            }),
            "Local MCP"
        );
    }
}
