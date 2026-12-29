//! Streaming multi-turn chat and native tool calling backed by `genai`.

use super::llm::{
    LLM_REQUEST_TIMEOUT, LlmBackend, complete_local_mcp, format_genai_error, genai_client,
    resolve_genai_target,
};
use super::providers::CompletionOptions;
use super::secrets::LlmSecretStore;
use anyhow::{Result, anyhow};
use futures_util::StreamExt;
use genai::chat::{
    ChatMessage, ChatRequest, ChatStreamEvent, ContentPart, MessageContent, Tool, ToolCall,
    ToolResponse,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Role of a message in a multi-turn agent conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRole {
    System,
    User,
    Assistant,
    Tool,
}

/// A finalized native tool invocation emitted by or sent to an LLM.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

/// A single turn in a multi-turn agent conversation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentMessage {
    pub role: AgentRole,
    pub content: String,
    pub tool_calls: Vec<AgentToolCall>,
    pub tool_call_id: Option<String>,
    pub tool_name: Option<String>,
}

/// JSON Schema specification for a tool exposed to the LLM.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

/// Incremental events emitted while streaming an agent chat completion.
#[derive(Debug, Clone)]
pub enum AgentStreamEvent {
    TextDelta(String),
    ReasoningDelta(String),
    ToolCall(AgentToolCall),
    Done {
        full_text: String,
        tool_calls: Vec<AgentToolCall>,
    },
    Error(String),
}

fn to_genai_tool(spec: &AgentToolSpec) -> Tool {
    let mut tool = Tool::new(spec.name.clone()).with_schema(spec.parameters.clone());
    if !spec.description.is_empty() {
        tool = tool.with_description(spec.description.clone());
    }
    tool
}

fn build_chat_request(
    messages: &[AgentMessage],
    tools: &[AgentToolSpec],
    include_tools: bool,
) -> ChatRequest {
    let mut system_parts: Vec<&str> = Vec::new();
    let mut chat_messages: Vec<ChatMessage> = Vec::with_capacity(messages.len());

    for msg in messages {
        match msg.role {
            AgentRole::System => {
                if !msg.content.is_empty() {
                    system_parts.push(msg.content.as_str());
                }
            }
            AgentRole::User => {
                chat_messages.push(ChatMessage::user(msg.content.clone()));
            }
            AgentRole::Assistant => {
                if include_tools && !msg.tool_calls.is_empty() {
                    let mut parts: Vec<ContentPart> = Vec::with_capacity(
                        msg.tool_calls.len() + usize::from(!msg.content.is_empty()),
                    );
                    if !msg.content.is_empty() {
                        parts.push(ContentPart::Text(msg.content.clone()));
                    }
                    for tc in &msg.tool_calls {
                        parts.push(ContentPart::ToolCall(ToolCall {
                            call_id: tc.id.clone(),
                            fn_name: tc.name.clone(),
                            fn_arguments: tc.arguments.clone(),
                            thought_signatures: None,
                        }));
                    }
                    chat_messages.push(ChatMessage::assistant(MessageContent::from_parts(parts)));
                } else if !msg.tool_calls.is_empty() {
                    // When retrying without native tools, keep prior tool invocations readable.
                    let calls_summary = serde_json::to_string(&msg.tool_calls).unwrap_or_default();
                    let combined = if msg.content.is_empty() {
                        format!("[tool_calls]: {calls_summary}")
                    } else {
                        format!("{}\n[tool_calls]: {calls_summary}", msg.content)
                    };
                    chat_messages.push(ChatMessage::assistant(combined));
                } else {
                    chat_messages.push(ChatMessage::assistant(msg.content.clone()));
                }
            }
            AgentRole::Tool => {
                if include_tools {
                    let call_id = msg.tool_call_id.clone().unwrap_or_default();
                    let mut response = ToolResponse::new(call_id, msg.content.clone());
                    if let Some(ref name) = msg.tool_name {
                        response = response.with_fn_name(name.clone());
                    }
                    chat_messages.push(ChatMessage::from(response));
                } else {
                    let label = msg
                        .tool_name
                        .as_deref()
                        .or(msg.tool_call_id.as_deref())
                        .unwrap_or("tool");
                    chat_messages.push(ChatMessage::user(format!(
                        "[tool result ({label})]: {}",
                        msg.content
                    )));
                }
            }
        }
    }

    let mut req = ChatRequest::new(chat_messages);
    if !system_parts.is_empty() {
        req = req.with_system(system_parts.join("\n\n"));
    }
    if include_tools && !tools.is_empty() {
        req = req.with_tools(tools.iter().map(to_genai_tool));
    }
    req
}

fn normalize_tool_arguments(arguments: Value) -> Value {
    match arguments {
        Value::String(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                json!({})
            } else {
                serde_json::from_str::<Value>(trimmed).unwrap_or(Value::String(raw))
            }
        }
        other => other,
    }
}

fn convert_genai_tool_call(tc: ToolCall) -> AgentToolCall {
    AgentToolCall {
        id: tc.call_id,
        name: tc.fn_name,
        arguments: normalize_tool_arguments(tc.fn_arguments),
    }
}

/// Detects provider HTTP 400/422/501 responses indicating that the model or endpoint
/// does not support native function/tool calling.
fn is_tools_unsupported_error(err: &genai::Error) -> bool {
    let (status_code, text): (Option<u16>, String) = match err {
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
            (Some(status.as_u16()), body.to_ascii_lowercase())
        }
        genai::Error::WebStream { error, .. } => {
            if let Some(inner) = error.downcast_ref::<genai::Error>() {
                return is_tools_unsupported_error(inner);
            }
            (None, err.to_string().to_ascii_lowercase())
        }
        genai::Error::ChatResponse { body, .. } => {
            (Some(400), body.to_string().to_ascii_lowercase())
        }
        _ => (
            err.status().map(|s| s.as_u16()),
            err.to_string().to_ascii_lowercase(),
        ),
    };

    let status_eligible = matches!(status_code, Some(400 | 422 | 501));
    if !status_eligible {
        return false;
    }

    let mentions_tools = text.contains("tool") || text.contains("function");
    let mentions_unsupported = text.contains("does not support")
        || text.contains("not supported")
        || text.contains("unsupported")
        || text.contains("unknown field")
        || text.contains("unrecognized");
    mentions_tools && mentions_unsupported
}

/// Stream a multi-turn chat completion with optional native tool calling.
///
/// Automatically retries once without native tool definitions when a provider returns
/// an explicit tools-unsupported HTTP 400/422/501 error before streaming output, so
/// callers can fall back to text/JSON tool parsing seamlessly.
pub async fn stream_chat_with_tools(
    backend: &LlmBackend,
    messages: &[AgentMessage],
    tools: &[AgentToolSpec],
    opts: CompletionOptions,
    cancel: &AtomicBool,
    on_event: impl FnMut(AgentStreamEvent) + Send,
) -> Result<()> {
    let store = LlmSecretStore::new();
    stream_chat_with_tools_with_store(backend, messages, tools, opts, &store, cancel, on_event)
        .await
}

/// Stream a multi-turn chat completion using an explicit [`LlmSecretStore`] (primarily for tests).
pub async fn stream_chat_with_tools_with_store(
    backend: &LlmBackend,
    messages: &[AgentMessage],
    tools: &[AgentToolSpec],
    opts: CompletionOptions,
    store: &LlmSecretStore,
    cancel: &AtomicBool,
    mut on_event: impl FnMut(AgentStreamEvent) + Send,
) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        on_event(AgentStreamEvent::Done {
            full_text: String::new(),
            tool_calls: Vec::new(),
        });
        return Ok(());
    }

    if let LlmBackend::LocalMcp { socket_path } = backend {
        let system = messages
            .iter()
            .filter(|m| m.role == AgentRole::System)
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        let user = messages
            .iter()
            .filter(|m| m.role != AgentRole::System)
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        match complete_local_mcp(socket_path, &system, &user).await {
            Ok(text) => {
                if !text.is_empty() {
                    on_event(AgentStreamEvent::TextDelta(text.clone()));
                }
                on_event(AgentStreamEvent::Done {
                    full_text: text,
                    tool_calls: Vec::new(),
                });
                return Ok(());
            }
            Err(err) => {
                let msg = err.to_string();
                on_event(AgentStreamEvent::Error(msg.clone()));
                return Err(err);
            }
        }
    }

    let client = genai_client()?;
    let mut include_tools = !tools.is_empty();
    let mut retried_without_tools = false;

    loop {
        if cancel.load(Ordering::Relaxed) {
            on_event(AgentStreamEvent::Done {
                full_text: String::new(),
                tool_calls: Vec::new(),
            });
            return Ok(());
        }

        let resolved = resolve_genai_target(backend, opts, store)?;
        let chat_options = resolved
            .chat_options
            .with_capture_content(true)
            .with_capture_tool_calls(true)
            .with_capture_reasoning_content(true)
            .with_stream_header_timeout(LLM_REQUEST_TIMEOUT)
            .with_stream_read_timeout(LLM_REQUEST_TIMEOUT);

        let chat_req = build_chat_request(messages, tools, include_tools);
        let stream_resp = match client
            .exec_chat_stream(resolved.target, chat_req, Some(&chat_options))
            .await
        {
            Ok(resp) => resp,
            Err(err) => {
                if include_tools && !retried_without_tools && is_tools_unsupported_error(&err) {
                    tracing::warn!(
                        "provider rejected native tools ({err}); retrying stream once without tools"
                    );
                    include_tools = false;
                    retried_without_tools = true;
                    continue;
                }
                let formatted = format_genai_error(
                    resolved.provider_label,
                    err,
                    resolved.secret_for_redaction.as_deref().map(String::as_str),
                );
                on_event(AgentStreamEvent::Error(formatted.to_string()));
                return Err(formatted);
            }
        };

        let mut stream = stream_resp.stream;
        let mut full_text = String::new();
        let mut fallback_tool_calls: BTreeMap<String, ToolCall> = BTreeMap::new();
        let mut emitted_any_output = false;
        let mut should_retry_without_tools = false;
        let mut finished = false;

        loop {
            if cancel.load(Ordering::Relaxed) {
                on_event(AgentStreamEvent::Done {
                    full_text,
                    tool_calls: Vec::new(),
                });
                return Ok(());
            }

            let next_item = tokio::select! {
                item = stream.next() => item,
                _ = tokio::time::sleep(CANCEL_POLL_INTERVAL) => {
                    continue;
                }
            };

            let Some(item) = next_item else {
                break;
            };

            match item {
                Ok(
                    ChatStreamEvent::Start
                    | ChatStreamEvent::Heartbeat
                    | ChatStreamEvent::ThoughtSignatureChunk(_),
                ) => {}
                Ok(ChatStreamEvent::Chunk(chunk)) => {
                    if !chunk.content.is_empty() {
                        emitted_any_output = true;
                        full_text.push_str(&chunk.content);
                        on_event(AgentStreamEvent::TextDelta(chunk.content));
                    }
                }
                Ok(ChatStreamEvent::ReasoningChunk(chunk)) => {
                    if !chunk.content.is_empty() {
                        emitted_any_output = true;
                        on_event(AgentStreamEvent::ReasoningDelta(chunk.content));
                    }
                }
                Ok(ChatStreamEvent::ToolCallChunk(tc_chunk)) => {
                    // Track the latest state per call_id as a fallback if the server closes the
                    // stream without a terminal `StreamEnd`; finalized parsed tool calls are
                    // emitted once at `ChatStreamEvent::End`.
                    let tc = tc_chunk.tool_call;
                    fallback_tool_calls.insert(tc.call_id.clone(), tc);
                }
                Ok(ChatStreamEvent::End(end)) => {
                    if full_text.is_empty()
                        && let Some(captured) = end.captured_first_text()
                        && !captured.is_empty()
                    {
                        full_text.push_str(captured);
                        on_event(AgentStreamEvent::TextDelta(captured.to_string()));
                    }
                    let tool_calls: Vec<AgentToolCall> = end
                        .captured_into_tool_calls()
                        .unwrap_or_default()
                        .into_iter()
                        .map(convert_genai_tool_call)
                        .collect();
                    for tc in &tool_calls {
                        on_event(AgentStreamEvent::ToolCall(tc.clone()));
                    }
                    on_event(AgentStreamEvent::Done {
                        full_text: std::mem::take(&mut full_text),
                        tool_calls,
                    });
                    finished = true;
                    break;
                }
                Err(err) => {
                    if include_tools
                        && !retried_without_tools
                        && !emitted_any_output
                        && is_tools_unsupported_error(&err)
                    {
                        tracing::warn!(
                            "provider rejected native tools during stream start ({err}); retrying once without tools"
                        );
                        should_retry_without_tools = true;
                        break;
                    }
                    let formatted = format_genai_error(
                        resolved.provider_label,
                        err,
                        resolved.secret_for_redaction.as_deref().map(String::as_str),
                    );
                    let msg = formatted.to_string();
                    on_event(AgentStreamEvent::Error(msg.clone()));
                    return Err(anyhow!(msg));
                }
            }
        }

        if should_retry_without_tools {
            include_tools = false;
            retried_without_tools = true;
            continue;
        }

        if !finished {
            let tool_calls: Vec<AgentToolCall> = fallback_tool_calls
                .into_values()
                .map(convert_genai_tool_call)
                .collect();
            for tc in &tool_calls {
                on_event(AgentStreamEvent::ToolCall(tc.clone()));
            }
            on_event(AgentStreamEvent::Done {
                full_text,
                tool_calls,
            });
        }

        return Ok(());
    }
}
