//! Local mock-SSE streaming chat and tool-calling tests.

use super::super::llm::LlmBackend;
use super::super::providers::CompletionOptions;
use super::super::secrets::LlmSecretStore;
use super::super::stream::{
    AgentMessage, AgentRole, AgentStreamEvent, AgentToolCall, AgentToolSpec,
    stream_chat_with_tools_with_store,
};
use serde_json::json;
use std::sync::atomic::AtomicBool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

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
