//! Local mock-HTTP completion, model listing, and error diagnosis tests.

use super::super::diagnosis::{ErrorDiagnosisRequest, diagnose_command_error};
use super::super::llm::{LlmBackend, complete_prompt_with_store, list_llm_models};
use super::super::providers::CompletionOptions;
use super::super::secrets::LlmSecretStore;
use serde_json::json;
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
