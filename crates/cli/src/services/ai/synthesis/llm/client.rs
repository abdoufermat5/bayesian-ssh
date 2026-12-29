//! HTTP/`genai` client construction, target resolution, completion dispatch, and model discovery.

use super::super::providers::{
    CompletionOptions, format_http_error, genai_base_url, infer_openai_compatible_adapter,
    is_azure_openai_endpoint, is_openrouter_endpoint, is_reasoning_model,
    normalize_openai_chat_url, normalize_openai_models_url, validate_endpoint_url,
};
use super::super::secrets::{LlmSecretStore, resolve_api_key_spec};
use super::{LLM_REQUEST_TIMEOUT, LlmBackend, OPENROUTER_REFERER, OPENROUTER_TITLE};
use anyhow::{Context, Result, anyhow, bail};
use genai::adapter::AdapterKind;
use genai::chat::{ChatOptions, ChatRequest, ChatResponseFormat};
use genai::resolver::{AuthData, Endpoint};
use genai::{Client as GenaiClient, Headers, ModelIden, ServiceTarget};
use std::sync::OnceLock;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use zeroize::Zeroizing;

const HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const HTTP_OVERALL_TIMEOUT: Duration = Duration::from_secs(300);
const DEFAULT_ANTHROPIC_MAX_TOKENS: u32 = 2048;
const MAX_ERROR_BODY_BYTES: usize = 4096;

pub(in crate::services::ai::synthesis) fn http_client() -> Result<&'static reqwest::Client> {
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

pub(in crate::services::ai::synthesis) fn genai_client() -> Result<&'static GenaiClient> {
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

pub(in crate::services::ai::synthesis) struct ResolvedGenaiTarget {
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
pub(in crate::services::ai::synthesis) fn resolve_genai_target(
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
pub(in crate::services::ai::synthesis) fn format_genai_error(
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

pub(in crate::services::ai::synthesis) async fn complete_local_mcp(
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
