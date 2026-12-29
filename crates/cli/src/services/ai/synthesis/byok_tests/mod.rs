//! Unit and local mock-HTTP tests for BYOK secret storage, URL normalization, and LLM dispatch.

mod mock_http;
mod streaming;

use super::providers::{
    LlmProviderPreset, extract_anthropic_text, extract_json_object, extract_ollama_text,
    extract_openai_text, format_http_error, genai_base_url, infer_openai_compatible_adapter,
    is_local_no_key_endpoint, is_reasoning_model, normalize_anthropic_messages_url,
    normalize_ollama_url, normalize_openai_chat_url, normalize_openai_models_url,
    validate_endpoint_url,
};
use super::secrets::{
    ApiKeyStatus, LlmSecretStore, inspect_api_key_spec, looks_like_raw_api_key, provider_secret_id,
    resolve_api_key_spec, validate_api_key_spec,
};
use genai::adapter::AdapterKind;
use serde_json::json;

#[test]
fn normalizes_provider_urls_without_breaking_custom_paths() {
    assert_eq!(
        normalize_openai_chat_url("https://api.openai.com").unwrap(),
        "https://api.openai.com/v1/chat/completions"
    );
    assert_eq!(
        normalize_openai_chat_url("https://api.openai.com/v1/").unwrap(),
        "https://api.openai.com/v1/chat/completions"
    );
    assert_eq!(
        normalize_openai_chat_url("https://proxy.example/v1/chat/completions").unwrap(),
        "https://proxy.example/v1/chat/completions"
    );
    assert_eq!(
        normalize_openai_chat_url("https://generativelanguage.googleapis.com/v1beta/openai")
            .unwrap(),
        "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions"
    );
    assert_eq!(
        normalize_openai_chat_url(
            "https://my.openai.azure.com/openai/deployments/gpt4?api-version=2024-02-01"
        )
        .unwrap(),
        "https://my.openai.azure.com/openai/deployments/gpt4/v1/chat/completions?api-version=2024-02-01"
    );
    assert_eq!(
        normalize_openai_models_url("https://openrouter.ai/api/v1/chat/completions").unwrap(),
        "https://openrouter.ai/api/v1/models"
    );
    assert_eq!(
        normalize_anthropic_messages_url("https://api.anthropic.com").unwrap(),
        "https://api.anthropic.com/v1/messages"
    );
    assert_eq!(
        normalize_anthropic_messages_url("https://api.anthropic.com/v1/messages").unwrap(),
        "https://api.anthropic.com/v1/messages"
    );
    assert_eq!(
        normalize_ollama_url("http://127.0.0.1:11434").unwrap(),
        ("http://127.0.0.1:11434/api/chat".to_string(), false)
    );
    assert_eq!(
        normalize_ollama_url("http://127.0.0.1:11434/api/generate").unwrap(),
        ("http://127.0.0.1:11434/api/generate".to_string(), true)
    );
    assert!(validate_endpoint_url("file:///etc/passwd").is_err());
    assert!(validate_endpoint_url("https://").is_err());
}

#[test]
fn reasoning_models_and_content_extractors_handle_edge_cases() {
    assert!(is_reasoning_model("o1-mini"));
    assert!(is_reasoning_model("o3"));
    assert!(is_reasoning_model("openai/o4-mini"));
    assert!(is_reasoning_model("gpt-5-mini"));
    assert!(!is_reasoning_model("gpt-4o-mini"));

    let openai_array = json!({
        "choices": [{
            "message": {
                "content": [
                    { "type": "text", "text": "hello" },
                    { "type": "text", "text": "world" }
                ]
            }
        }]
    });
    assert_eq!(extract_openai_text(&openai_array).unwrap(), "hello\nworld");

    let anthropic_thinking = json!({
        "content": [
            { "type": "thinking", "thinking": "internal thoughts" },
            { "type": "text", "text": "{\"command\":\"ss -tulpn\"}" }
        ]
    });
    assert_eq!(
        extract_anthropic_text(&anthropic_thinking).unwrap(),
        "{\"command\":\"ss -tulpn\"}"
    );

    assert_eq!(
        extract_ollama_text(&json!({ "message": { "content": "OK" } })).unwrap(),
        "OK"
    );
    assert_eq!(
        extract_ollama_text(&json!({ "response": "legacy" })).unwrap(),
        "legacy"
    );
}

#[test]
fn extracts_json_object_from_fenced_and_prose_responses() {
    let prose = "Sure! Here is the JSON:\n```json\n{\"command\":\"df -h\",\"risk_level\":\"low\"}\n```\nHope that helps.";
    assert_eq!(
        extract_json_object(prose),
        Some("{\"command\":\"df -h\",\"risk_level\":\"low\"}")
    );
    let braces = "Result -> {\"a\":\"{not nested}\",\"b\":{\"c\":1}} trailing text";
    assert_eq!(
        extract_json_object(braces),
        Some("{\"a\":\"{not nested}\",\"b\":{\"c\":1}}")
    );
}

#[test]
fn secret_store_round_trips_and_rejects_raw_keys_in_env_field() {
    let tmp = tempfile::tempdir().unwrap();
    let store = LlmSecretStore::with_dir(tmp.path().to_path_buf(), false);
    let id = provider_secret_id("openai", "https://api.openai.com/v1");

    store.set(&id, "test-secret-value-123").unwrap();
    let spec = format!("secret:{id}");
    assert_eq!(
        resolve_api_key_spec(&spec, &store, false)
            .unwrap()
            .unwrap()
            .as_str(),
        "test-secret-value-123"
    );
    assert!(matches!(
        inspect_api_key_spec(&spec, &store, false),
        ApiKeyStatus::StoredVault(_)
    ));

    store.delete(&id).unwrap();
    assert!(matches!(
        inspect_api_key_spec(&spec, &store, false),
        ApiKeyStatus::StoredMissing(_)
    ));

    assert!(looks_like_raw_api_key("sk-proj-abcdef123456"));
    assert!(validate_api_key_spec("sk-ant-api03-secret", false).is_err());
    assert!(validate_api_key_spec("env:OPENAI_API_KEY", false).unwrap() == "OPENAI_API_KEY");
    assert!(validate_api_key_spec("", true).unwrap().is_empty());
    assert!(validate_api_key_spec("", false).is_err());

    let msg = format_http_error(
        "OpenAI",
        401,
        r#"{"error":{"message":"Invalid key sk-fake-123"}}"#,
        Some("sk-fake-123"),
    );
    assert!(msg.contains("401"));
    assert!(msg.contains("[REDACTED]"));
    assert!(!msg.contains("sk-fake-123"));
}

#[test]
fn lm_studio_preset_and_genai_base_url_normalization() {
    assert_eq!(LlmProviderPreset::ALL.len(), 10);
    assert_eq!(LlmProviderPreset::ALL[1], LlmProviderPreset::Ollama);
    assert_eq!(LlmProviderPreset::ALL[2], LlmProviderPreset::LmStudio);

    let lm = LlmProviderPreset::LmStudio;
    assert_eq!(lm.label(), "LM Studio");
    assert_eq!(lm.slug(), "lmstudio");
    assert_eq!(lm.default_endpoint(), "http://127.0.0.1:1234/v1");
    assert_eq!(lm.default_model(), "local-model");
    assert_eq!(lm.default_env_var(), "");
    assert!(!lm.needs_api_key_field());

    assert_eq!(
        LlmProviderPreset::infer_from_endpoint("http://127.0.0.1:1234/v1", false),
        LlmProviderPreset::LmStudio
    );
    assert_eq!(
        LlmProviderPreset::infer_from_endpoint("http://lmstudio.local:8000/v1", false),
        LlmProviderPreset::LmStudio
    );
    assert!(is_local_no_key_endpoint("http://127.0.0.1:11434"));
    assert!(is_local_no_key_endpoint("http://localhost:1234/v1"));
    assert!(!is_local_no_key_endpoint("https://api.openai.com/v1"));

    assert_eq!(
        infer_openai_compatible_adapter("https://openrouter.ai/api/v1"),
        AdapterKind::OpenRouter
    );
    assert_eq!(
        infer_openai_compatible_adapter("https://generativelanguage.googleapis.com/v1beta/openai"),
        AdapterKind::Gemini
    );
    assert_eq!(
        infer_openai_compatible_adapter("https://api.groq.com/openai/v1"),
        AdapterKind::Groq
    );
    assert_eq!(
        infer_openai_compatible_adapter("https://api.deepseek.com/v1"),
        AdapterKind::DeepSeek
    );
    assert_eq!(
        infer_openai_compatible_adapter("http://127.0.0.1:1234/v1"),
        AdapterKind::OpenAI
    );

    assert_eq!(
        genai_base_url("http://127.0.0.1:1234/v1", AdapterKind::OpenAI).unwrap(),
        "http://127.0.0.1:1234/v1/"
    );
    assert_eq!(
        genai_base_url("http://127.0.0.1:11434/api/chat", AdapterKind::Ollama).unwrap(),
        "http://127.0.0.1:11434/"
    );
    assert_eq!(
        genai_base_url(
            "https://api.anthropic.com/v1/messages",
            AdapterKind::Anthropic
        )
        .unwrap(),
        "https://api.anthropic.com/v1/"
    );
    assert_eq!(
        genai_base_url(
            "https://generativelanguage.googleapis.com/v1beta/openai",
            AdapterKind::Gemini
        )
        .unwrap(),
        "https://generativelanguage.googleapis.com/v1beta/"
    );
    assert_eq!(
        genai_base_url("https://openrouter.ai/api/v1", AdapterKind::OpenRouter).unwrap(),
        "https://openrouter.ai/api/v1/"
    );
}
