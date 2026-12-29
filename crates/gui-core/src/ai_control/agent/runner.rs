//! Streaming LLM agent loop and live tool-calling runner.

use std::collections::HashMap;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Instant;

use anyhow::{Result, anyhow};
use bayesian_ssh::services::ai::synthesis::{
    AgentMessage, AgentRole, AgentStreamEvent, AgentToolCall, AgentToolSpec, CompletionOptions,
    LlmBackend, stream_chat_with_tools,
};
use bayesian_ssh::services::ai::types::Policy;
use uuid::Uuid;

use super::context::agent_tool_specs;
use super::fallback::extract_fallback_tool_call;
use super::helpers::{
    append_assistant_delta, finish_assistant_entry, is_active_gen, push_tool_message,
};
use super::tool_exec::{LoopControl, dispatch_tool_call};
use super::types::{
    AgentEntry, AgentEntryKind, AgentHostBridge, DELTA_EMIT_INTERVAL, ExecTimings,
    MAX_AUTO_READONLY_STEPS, ResponseVerbosity, SessionAgentRuntime,
};
use crate::ai_control::run_control_io_value;
use crate::events::CoreEvent;

/// Pluggable LLM streaming invocation (production uses `stream_chat_with_tools`; tests use mocks).
pub(super) type LlmStreamFn = dyn Fn(
        &[AgentMessage],
        &[AgentToolSpec],
        CompletionOptions,
        &AtomicBool,
        &mut (dyn FnMut(AgentStreamEvent) + Send),
    ) -> Result<()>
    + Send
    + Sync;

pub(super) fn make_live_llm_runner(backend: LlmBackend) -> Box<LlmStreamFn> {
    Box::new(move |messages, tools, opts, cancel, on_event| {
        run_control_io_value(async {
            stream_chat_with_tools(&backend, messages, tools, opts, cancel, |ev| {
                on_event(ev);
            })
            .await
        })
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal orchestrator passing explicit thread-safe state handles"
)]
pub(super) fn run_agent_loop(
    sessions: &Arc<Mutex<HashMap<Uuid, SessionAgentRuntime>>>,
    bus: &crate::events::EventBus,
    session_id: Uuid,
    exec_session_id: Uuid,
    my_gen: u64,
    cancel_flag: &AtomicBool,
    policy: &Policy,
    verbosity: ResponseVerbosity,
    all_secrets: &[String],
    bridge: &dyn AgentHostBridge,
    llm_runner: &LlmStreamFn,
    timings: ExecTimings,
) {
    let tools = agent_tool_specs();
    let opts = CompletionOptions {
        temperature: Some(0.2),
        max_tokens: Some(match verbosity {
            ResponseVerbosity::Concise => 1024,
            ResponseVerbosity::Detailed => 2048,
        }),
        json_mode: false,
    };

    // Upper bound on total loop iterations per turn to guarantee termination even if a model
    // repeatedly calls unknown tools.
    for _iteration in 0..(MAX_AUTO_READONLY_STEPS + 4) {
        if cancel_flag.load(Ordering::SeqCst) || !is_active_gen(sessions, session_id, my_gen) {
            return;
        }

        let (messages, assistant_entry_id) = {
            let mut guard = sessions.lock().unwrap_or_else(|p| p.into_inner());
            let Some(rt) = guard.get_mut(&session_id) else {
                return;
            };
            if rt.turn_gen != my_gen {
                return;
            }
            let entry = AgentEntry::new(AgentEntryKind::AssistantText {
                text: String::new(),
                reasoning: String::new(),
                streaming: true,
                offline: false,
            });
            let id = entry.id;
            rt.state.entries.push(entry);
            (rt.state.history.clone(), id)
        };
        bus.emit(CoreEvent::AiControlUpdated);

        let mut accumulated_text = String::new();
        let mut streamed_tool_calls: Vec<AgentToolCall> = Vec::new();
        let mut done_text: Option<String> = None;
        let mut done_tool_calls: Option<Vec<AgentToolCall>> = None;
        let mut stream_error: Option<String> = None;
        let mut last_emit = Instant::now() - DELTA_EMIT_INTERVAL;

        let stream_res = llm_runner(
            &messages,
            &tools,
            opts,
            cancel_flag,
            &mut |event| match event {
                AgentStreamEvent::TextDelta(delta) => {
                    if delta.is_empty() {
                        return;
                    }
                    accumulated_text.push_str(&delta);
                    if let Ok(mut guard) = sessions.lock()
                        && let Some(rt) = guard.get_mut(&session_id)
                        && rt.turn_gen == my_gen
                    {
                        append_assistant_delta(
                            &mut rt.state.entries,
                            assistant_entry_id,
                            Some(&delta),
                            None,
                        );
                    }
                    if last_emit.elapsed() >= DELTA_EMIT_INTERVAL {
                        bus.emit(CoreEvent::AiControlUpdated);
                        last_emit = Instant::now();
                    }
                }
                AgentStreamEvent::ReasoningDelta(delta) => {
                    if delta.is_empty() {
                        return;
                    }
                    if let Ok(mut guard) = sessions.lock()
                        && let Some(rt) = guard.get_mut(&session_id)
                        && rt.turn_gen == my_gen
                    {
                        append_assistant_delta(
                            &mut rt.state.entries,
                            assistant_entry_id,
                            None,
                            Some(&delta),
                        );
                    }
                    if last_emit.elapsed() >= DELTA_EMIT_INTERVAL {
                        bus.emit(CoreEvent::AiControlUpdated);
                        last_emit = Instant::now();
                    }
                }
                AgentStreamEvent::ToolCall(tc) => {
                    if !streamed_tool_calls
                        .iter()
                        .any(|existing| existing.id == tc.id)
                    {
                        streamed_tool_calls.push(tc);
                    }
                }
                AgentStreamEvent::Done {
                    full_text,
                    tool_calls,
                } => {
                    done_text = Some(full_text);
                    done_tool_calls = Some(tool_calls);
                }
                AgentStreamEvent::Error(msg) => {
                    stream_error = Some(msg);
                }
            },
        );

        if cancel_flag.load(Ordering::SeqCst) || !is_active_gen(sessions, session_id, my_gen) {
            return;
        }

        let final_text = done_text
            .filter(|t| !t.is_empty())
            .unwrap_or(accumulated_text);

        if let Err(err) = stream_res.and_then(|()| {
            if let Some(msg) = stream_error {
                Err(anyhow!(msg))
            } else {
                Ok(())
            }
        }) {
            if let Ok(mut guard) = sessions.lock()
                && let Some(rt) = guard.get_mut(&session_id)
                && rt.turn_gen == my_gen
            {
                finish_assistant_entry(&mut rt.state.entries, assistant_entry_id, &final_text);
                rt.state.busy = false;
                rt.state.last_error = Some(err.to_string());
                rt.state
                    .entries
                    .push(AgentEntry::new(AgentEntryKind::Notice {
                        text: format!("LLM error: {err}"),
                        is_warning: true,
                    }));
            }
            bus.emit(CoreEvent::AiControlUpdated);
            return;
        }

        let mut tool_calls = done_tool_calls
            .filter(|tcs| !tcs.is_empty())
            .unwrap_or(streamed_tool_calls);
        if tool_calls.is_empty()
            && let Some(fallback_tc) = extract_fallback_tool_call(&final_text)
        {
            tool_calls.push(fallback_tc);
        }

        {
            let mut guard = sessions.lock().unwrap_or_else(|p| p.into_inner());
            let Some(rt) = guard.get_mut(&session_id) else {
                return;
            };
            if rt.turn_gen != my_gen {
                return;
            }
            finish_assistant_entry(&mut rt.state.entries, assistant_entry_id, &final_text);
            rt.state.history.push(AgentMessage {
                role: AgentRole::Assistant,
                content: final_text.clone(),
                tool_calls: tool_calls.clone(),
                tool_call_id: None,
                tool_name: None,
            });

            if tool_calls.is_empty() {
                rt.state.busy = false;
                drop(guard);
                bus.emit(CoreEvent::AiControlUpdated);
                return;
            }
        }
        bus.emit(CoreEvent::AiControlUpdated);

        // Process the primary tool call for this step; if the model emitted extra parallel tool
        // calls, respond cleanly to them so conversation history stays protocol-valid.
        let primary = tool_calls[0].clone();
        if tool_calls.len() > 1
            && let Ok(mut guard) = sessions.lock()
            && let Some(rt) = guard.get_mut(&session_id)
            && rt.turn_gen == my_gen
        {
            for skipped in &tool_calls[1..] {
                push_tool_message(
                    &mut rt.state.history,
                    &skipped.id,
                    &skipped.name,
                    "Skipped: only one tool call is executed per step for operator safety."
                        .to_string(),
                );
            }
        }

        if dispatch_tool_call(
            sessions,
            bus,
            session_id,
            exec_session_id,
            my_gen,
            cancel_flag,
            policy,
            all_secrets,
            bridge,
            timings,
            primary,
        ) == LoopControl::Stop
        {
            return;
        }
    }

    if let Ok(mut guard) = sessions.lock()
        && let Some(rt) = guard.get_mut(&session_id)
        && rt.turn_gen == my_gen
    {
        rt.state.busy = false;
        rt.state
            .entries
            .push(AgentEntry::new(AgentEntryKind::Notice {
                text: "Stopped assistant turn after reaching step limit.".to_string(),
                is_warning: true,
            }));
    }
    bus.emit(CoreEvent::AiControlUpdated);
}
