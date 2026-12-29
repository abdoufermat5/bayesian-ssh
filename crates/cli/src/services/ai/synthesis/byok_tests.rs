//! Unit and local mock-HTTP tests for BYOK secret storage, URL normalization, and LLM dispatch.

use super::diagnosis::{ErrorDiagnosisRequest, diagnose_command_error};
use super::llm::{LlmBackend, complete_prompt_with_store, list_llm_models};
use super::providers::{
    CompletionOptions, LlmProviderPreset, extract_anthropic_text, extract_json_object,
    extract_ollama_text, extract_openai_text, format_http_error, genai_base_url,
    infer_openai_compatible_adapter, is_local_no_key_endpoint, is_reasoning_model,
    normalize_anthropic_messages_url, normalize_ollama_url, normalize_openai_chat_url,
    normalize_openai_models_url, validate_endpoint_url,
};
use super::secrets::{
    ApiKeyStatus, LlmSecretStore, inspect_api_key_spec, looks_like_raw_api_key, provider_secret_id,
    resolve_api_key_spec, validate_api_key_spec,
};
use super::stream::{
    AgentMessage, AgentRole, AgentStreamEvent, AgentToolCall, AgentToolSpec,
    stream_chat_with_tools_with_store,
};
use genai::adapter::AdapterKind;
use serde_json::json;
use std::sync::atomic::AtomicBool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn spawn_mock_http(status: u16, body: String) -> (String, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 8192];
        let mut collected = Vec::new();
        loop {
            let n = socket.read(&mut buf).await.unwrap_or(0);
            if n == 0 {
                break;
            }
            collected.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&collected);
            if let Some(idx) = text.find("\r\n\r\n") {
                let header = &text[..idx];
                let content_len = header
                    .lines()
                    .find_map(|line| {
                        let lower = line.to_ascii_lowercase();
                        lower
                            .strip_prefix("content-length:")
                            .and_then(|v| v.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                if collected.len() >= idx + 4 + content_len {
                    break;
                }
            }
        }
        let reason = match status {
            200 => "OK",
            401 => "Unauthorized",
            400 => "Bad Request",
            _ => "Error",
        };
        let resp = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = socket.write_all(resp.as_bytes()).await;
        let _ = socket.shutdown().await;
        String::from_utf8_lossy(&collected).into_owned()
    });
    (format!("http://{addr}"), handle)
}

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

#[tokio::test]
async fn mock_http_openai_omits_temp_for_reasoning_and_surfaces_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let store = LlmSecretStore::with_dir(tmp.path().to_path_buf(), false);
    store.set("p1", "fake-bearer-token").unwrap();

    let (base, handle) = spawn_mock_http(
        200,
        json!({ "choices": [{ "message": { "content": "OK" } }] }).to_string(),
    )
    .await;
    let backend = LlmBackend::OpenAiCompatible {
        endpoint: base,
        model: "o3-mini".to_string(),
        api_key_env: "secret:p1".to_string(),
    };
    let reply = complete_prompt_with_store(
        &backend,
        "sys",
        "ping",
        CompletionOptions {
            temperature: Some(0.1),
            max_tokens: Some(32),
            json_mode: false,
        },
        &store,
    )
    .await
    .unwrap();
    assert_eq!(reply, "OK");
    let raw_req = handle.await.unwrap();
    let lower_req = raw_req.to_ascii_lowercase();
    assert!(lower_req.contains("authorization: bearer fake-bearer-token"));
    assert!(!raw_req.contains("\"temperature\""));
    assert!(raw_req.contains("\"max_completion_tokens\":32"));

    // Unauthenticated local server works with empty api_key_env.
    let (local_base, local_handle) = spawn_mock_http(
        200,
        json!({ "choices": [{ "message": { "content": "local ok" } }] }).to_string(),
    )
    .await;
    let local_backend = LlmBackend::OpenAiCompatible {
        endpoint: local_base,
        model: "qwen2.5".to_string(),
        api_key_env: String::new(),
    };
    assert_eq!(
        complete_prompt_with_store(
            &local_backend,
            "sys",
            "hi",
            CompletionOptions::default(),
            &store
        )
        .await
        .unwrap(),
        "local ok"
    );
    assert!(
        !local_handle
            .await
            .unwrap()
            .to_ascii_lowercase()
            .contains("authorization:")
    );

    // Non-2xx surfaces provider error JSON scrubbed of the API key.
    let (err_base, _) = spawn_mock_http(
        401,
        json!({ "error": { "message": "Bad key fake-bearer-token" } }).to_string(),
    )
    .await;
    let err_backend = LlmBackend::OpenAiCompatible {
        endpoint: err_base,
        model: "gpt-4o-mini".to_string(),
        api_key_env: "secret:p1".to_string(),
    };
    let err = complete_prompt_with_store(
        &err_backend,
        "sys",
        "hi",
        CompletionOptions::default(),
        &store,
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("401") && err.contains("[REDACTED]") && !err.contains("fake-bearer-token")
    );
}

#[tokio::test]
async fn mock_http_anthropic_skips_thinking_and_ollama_sets_json_mode() {
    let tmp = tempfile::tempdir().unwrap();
    let store = LlmSecretStore::with_dir(tmp.path().to_path_buf(), false);
    store.set("ant", "fake-ant-key").unwrap();

    let (base, handle) = spawn_mock_http(
        200,
        json!({
            "content": [
                { "type": "thinking", "thinking": "hmm" },
                { "type": "text", "text": "pong" }
            ]
        })
        .to_string(),
    )
    .await;
    let ant = LlmBackend::Anthropic {
        endpoint: base,
        model: "claude-sonnet-4-5".to_string(),
        api_key_env: "secret:ant".to_string(),
    };
    assert_eq!(
        complete_prompt_with_store(&ant, "sys", "ping", CompletionOptions::default(), &store)
            .await
            .unwrap(),
        "pong"
    );
    let ant_req = handle.await.unwrap().to_ascii_lowercase();
    assert!(ant_req.contains("x-api-key: fake-ant-key"));
    assert!(ant_req.contains("anthropic-version: 2023-06-01"));

    let (ollama_base, ollama_handle) = spawn_mock_http(
        200,
        json!({ "message": { "content": "{\"command\":\"uptime\"}" } }).to_string(),
    )
    .await;
    let ollama = LlmBackend::Ollama {
        endpoint: ollama_base,
        model: "llama3.2".to_string(),
    };
    assert_eq!(
        complete_prompt_with_store(
            &ollama,
            "sys",
            "ping",
            CompletionOptions {
                json_mode: true,
                temperature: Some(0.1),
                max_tokens: None,
            },
            &store
        )
        .await
        .unwrap(),
        "{\"command\":\"uptime\"}"
    );
    let ollama_req = ollama_handle.await.unwrap();
    assert!(ollama_req.contains("POST /api/chat"));
    assert!(ollama_req.contains("\"format\":\"json\""));
}

#[tokio::test]
async fn mock_http_models_and_diagnosis_used_llm_flag() {
    let (models_base, _) = spawn_mock_http(
        200,
        json!({ "models": [{ "name": "llama3.2" }, { "name": "qwen2.5-coder" }] }).to_string(),
    )
    .await;
    let models = list_llm_models(&LlmBackend::Ollama {
        endpoint: models_base,
        model: "llama3.2".to_string(),
    })
    .await
    .unwrap();
    assert_eq!(models, vec!["llama3.2", "qwen2.5-coder"]);

    let (bad_base, _) = spawn_mock_http(
        200,
        json!({ "message": { "content": "not valid json at all" } }).to_string(),
    )
    .await;
    let req = ErrorDiagnosisRequest {
        command: "curl http://127.0.0.1:9999".to_string(),
        exit_code: 7,
        cwd: None,
        host_os: Some("linux".to_string()),
        host_kind: Some("ssh".to_string()),
        output_tail: "Connection refused".to_string(),
    };
    let res = diagnose_command_error(
        Some(&LlmBackend::Ollama {
            endpoint: bad_base,
            model: "llama3.2".to_string(),
        }),
        &req,
        &[],
    )
    .await
    .unwrap();
    assert!(!res.used_llm);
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

async fn read_http_request(socket: &mut tokio::net::TcpStream) -> String {
    let mut buf = vec![0u8; 8192];
    let mut collected = Vec::new();
    loop {
        let n = socket.read(&mut buf).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        collected.extend_from_slice(&buf[..n]);
        let text = String::from_utf8_lossy(&collected);
        if let Some(idx) = text.find("\r\n\r\n") {
            let header = &text[..idx];
            let content_len = header
                .lines()
                .find_map(|line| {
                    let lower = line.to_ascii_lowercase();
                    lower
                        .strip_prefix("content-length:")
                        .and_then(|v| v.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            if collected.len() >= idx + 4 + content_len {
                break;
            }
        }
    }
    String::from_utf8_lossy(&collected).into_owned()
}

async fn spawn_mock_sse_sequence(
    responses: Vec<(u16, &'static str, String)>,
) -> (String, tokio::task::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let mut requests = Vec::new();
        for (status, content_type, body) in responses {
            let (mut socket, _) = listener.accept().await.unwrap();
            let req = read_http_request(&mut socket).await;
            requests.push(req);
            let reason = match status {
                200 => "OK",
                400 => "Bad Request",
                _ => "Error",
            };
            let resp = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = socket.write_all(resp.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
        requests
    });
    (format!("http://{addr}"), handle)
}

#[tokio::test]
async fn stream_chat_with_tools_parses_sse_text_reasoning_and_tool_calls() {
    let tmp = tempfile::tempdir().unwrap();
    let store = LlmSecretStore::with_dir(tmp.path().to_path_buf(), false);

    let sse_body = concat!(
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"thinking...\"},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"Checking \"},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"disk.\"},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"run_cmd\",\"arguments\":\"{\\\"cmd\\\":\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"df -h\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n"
    )
    .to_string();

    let (base, handle) = spawn_mock_sse_sequence(vec![(200, "text/event-stream", sse_body)]).await;
    let backend = LlmBackend::OpenAiCompatible {
        endpoint: format!("{base}/v1"),
        model: "local-model".to_string(),
        api_key_env: String::new(),
    };
    let messages = vec![
        AgentMessage {
            role: AgentRole::System,
            content: "You are an SSH ops agent.".to_string(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            tool_name: None,
        },
        AgentMessage {
            role: AgentRole::User,
            content: "Check disk usage".to_string(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            tool_name: None,
        },
    ];
    let tools = vec![AgentToolSpec {
        name: "run_cmd".to_string(),
        description: "Execute a shell command".to_string(),
        parameters: json!({
            "type": "object",
            "properties": { "cmd": { "type": "string" } },
            "required": ["cmd"]
        }),
    }];

    let cancel = AtomicBool::new(false);
    let mut events = Vec::new();
    stream_chat_with_tools_with_store(
        &backend,
        &messages,
        &tools,
        CompletionOptions::default(),
        &store,
        &cancel,
        |ev| events.push(ev),
    )
    .await
    .unwrap();

    let reqs = handle.await.unwrap();
    assert_eq!(reqs.len(), 1);
    assert!(reqs[0].contains("\"tools\""));
    assert!(reqs[0].contains("\"run_cmd\""));

    let mut texts = String::new();
    let mut reasoning = String::new();
    let mut emitted_calls = Vec::new();
    let mut done_event = None;
    for ev in events {
        match ev {
            AgentStreamEvent::TextDelta(t) => texts.push_str(&t),
            AgentStreamEvent::ReasoningDelta(r) => reasoning.push_str(&r),
            AgentStreamEvent::ToolCall(tc) => emitted_calls.push(tc),
            AgentStreamEvent::Done {
                full_text,
                tool_calls,
            } => done_event = Some((full_text, tool_calls)),
            AgentStreamEvent::Error(e) => panic!("unexpected error event: {e}"),
        }
    }

    assert_eq!(reasoning, "thinking...");
    assert_eq!(texts, "Checking disk.");
    let expected_call = AgentToolCall {
        id: "call_1".to_string(),
        name: "run_cmd".to_string(),
        arguments: json!({ "cmd": "df -h" }),
    };
    assert_eq!(emitted_calls, vec![expected_call.clone()]);
    let (done_text, done_calls) = done_event.expect("Done event must be emitted");
    assert_eq!(done_text, "Checking disk.");
    assert_eq!(done_calls, vec![expected_call]);
}

#[tokio::test]
async fn stream_chat_retries_once_without_tools_when_provider_rejects_tools() {
    let tmp = tempfile::tempdir().unwrap();
    let store = LlmSecretStore::with_dir(tmp.path().to_path_buf(), false);

    let err_body = json!({
        "error": { "message": "This model does not support tools" }
    })
    .to_string();
    let fallback_sse = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"Fallback JSON reply\"},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n"
    )
    .to_string();

    let (base, handle) = spawn_mock_sse_sequence(vec![
        (400, "application/json", err_body),
        (200, "text/event-stream", fallback_sse),
    ])
    .await;

    let backend = LlmBackend::OpenAiCompatible {
        endpoint: format!("{base}/v1"),
        model: "local-model".to_string(),
        api_key_env: String::new(),
    };
    let messages = vec![AgentMessage {
        role: AgentRole::User,
        content: "Hi".to_string(),
        tool_calls: Vec::new(),
        tool_call_id: None,
        tool_name: None,
    }];
    let tools = vec![AgentToolSpec {
        name: "ping".to_string(),
        description: "Ping host".to_string(),
        parameters: json!({ "type": "object", "properties": {} }),
    }];

    let cancel = AtomicBool::new(false);
    let mut final_text = String::new();
    stream_chat_with_tools_with_store(
        &backend,
        &messages,
        &tools,
        CompletionOptions::default(),
        &store,
        &cancel,
        |ev| {
            if let AgentStreamEvent::Done { full_text, .. } = ev {
                final_text = full_text;
            }
        },
    )
    .await
    .unwrap();

    assert_eq!(final_text, "Fallback JSON reply");
    let reqs = handle.await.unwrap();
    assert_eq!(reqs.len(), 2);
    assert!(reqs[0].contains("\"tools\""));
    assert!(!reqs[1].contains("\"tools\""));
}

#[tokio::test]
async fn stream_chat_honors_pre_set_cancellation_flag() {
    let tmp = tempfile::tempdir().unwrap();
    let store = LlmSecretStore::with_dir(tmp.path().to_path_buf(), false);
    let backend = LlmBackend::OpenAiCompatible {
        endpoint: "http://127.0.0.1:1/v1".to_string(),
        model: "local-model".to_string(),
        api_key_env: String::new(),
    };
    let cancel = AtomicBool::new(true);
    let mut saw_done = false;
    stream_chat_with_tools_with_store(
        &backend,
        &[],
        &[],
        CompletionOptions::default(),
        &store,
        &cancel,
        |ev| {
            if matches!(ev, AgentStreamEvent::Done { .. }) {
                saw_done = true;
            }
        },
    )
    .await
    .unwrap();
    assert!(saw_done);
}
