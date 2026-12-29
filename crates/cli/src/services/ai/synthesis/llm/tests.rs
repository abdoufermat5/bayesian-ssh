//! Unit tests for `LlmBackend`, `LlmProfile`, profile IDs, and display labels.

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
    let parsed: LlmProfile = serde_json::from_str(&json).expect("deserialize LlmProfile from JSON");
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
