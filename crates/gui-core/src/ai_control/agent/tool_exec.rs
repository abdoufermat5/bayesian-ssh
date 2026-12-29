//! Tool-call dispatch inside the agent loop (`read_terminal_screen` and `run_terminal_command`).

use std::collections::HashMap;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use bayesian_ssh::services::ai::synthesis::AgentToolCall;
use bayesian_ssh::services::ai::types::Policy;
use serde_json::Value;
use uuid::Uuid;

use super::bridge::execute_command_and_wait;
use super::helpers::{
    format_tool_exec_result, is_active_gen, push_tool_message, redact_clean, truncate_tail_chars,
    update_command_step,
};
use super::policy::evaluate_agent_command;
use super::types::{
    AgentEntry, AgentEntryKind, AgentHostBridge, CommandStepStatus, ExecTimings,
    MAX_AUTO_READONLY_STEPS, MAX_STEP_OUTPUT_TAIL_CHARS, MAX_TOOL_OUTPUT_CHARS,
    PendingCommandApproval, SessionAgentRuntime,
};
use crate::events::CoreEvent;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LoopControl {
    Continue,
    Stop,
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal tool dispatcher sharing explicit thread-safe loop handles"
)]
pub(super) fn dispatch_tool_call(
    sessions: &Arc<Mutex<HashMap<Uuid, SessionAgentRuntime>>>,
    bus: &crate::events::EventBus,
    session_id: Uuid,
    exec_session_id: Uuid,
    my_gen: u64,
    cancel_flag: &AtomicBool,
    policy: &Policy,
    all_secrets: &[String],
    bridge: &dyn AgentHostBridge,
    timings: ExecTimings,
    primary: AgentToolCall,
) -> LoopControl {
    match primary.name.as_str() {
        "read_terminal_screen" => handle_read_terminal_screen(
            sessions,
            bus,
            session_id,
            exec_session_id,
            my_gen,
            all_secrets,
            bridge,
            primary,
        ),
        "run_terminal_command" => handle_run_terminal_command(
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
        ),
        other => {
            if let Ok(mut guard) = sessions.lock()
                && let Some(rt) = guard.get_mut(&session_id)
                && rt.turn_gen == my_gen
            {
                push_tool_message(
                    &mut rt.state.history,
                    &primary.id,
                    other,
                    format!(
                        "Unsupported tool '{other}'. Available tools: run_terminal_command, read_terminal_screen."
                    ),
                );
            }
            LoopControl::Continue
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal tool handler sharing explicit loop handles"
)]
fn handle_read_terminal_screen(
    sessions: &Arc<Mutex<HashMap<Uuid, SessionAgentRuntime>>>,
    bus: &crate::events::EventBus,
    session_id: Uuid,
    exec_session_id: Uuid,
    my_gen: u64,
    all_secrets: &[String],
    bridge: &dyn AgentHostBridge,
    primary: AgentToolCall,
) -> LoopControl {
    let cap_hit = {
        let mut guard = sessions.lock().unwrap_or_else(|p| p.into_inner());
        let Some(rt) = guard.get_mut(&session_id) else {
            return LoopControl::Stop;
        };
        if rt.turn_gen != my_gen {
            return LoopControl::Stop;
        }
        if rt.state.consecutive_readonly_steps >= MAX_AUTO_READONLY_STEPS {
            rt.state.busy = false;
            rt.state.entries.push(AgentEntry::new(AgentEntryKind::Notice {
                text: format!(
                    "Paused after {MAX_AUTO_READONLY_STEPS} automatic read-only steps — ask to continue if needed."
                ),
                is_warning: true,
            }));
            true
        } else {
            rt.state.consecutive_readonly_steps += 1;
            false
        }
    };
    if cap_hit {
        bus.emit(CoreEvent::AiControlUpdated);
        return LoopControl::Stop;
    }

    let lines = primary
        .arguments
        .get("lines")
        .and_then(Value::as_u64)
        .map(|n| n.clamp(10, 200) as usize)
        .unwrap_or(80);
    let raw_tail = bridge.read_tail(exec_session_id, lines);
    let mut count = 0usize;
    let redacted_tail = redact_clean(&raw_tail, all_secrets, &mut count);
    let bounded = truncate_tail_chars(&redacted_tail, MAX_TOOL_OUTPUT_CHARS).to_string();

    if let Ok(mut guard) = sessions.lock()
        && let Some(rt) = guard.get_mut(&session_id)
        && rt.turn_gen == my_gen
    {
        if let Some(ctx) = rt.state.context_summary.as_mut() {
            ctx.redacted_count += count;
        }
        push_tool_message(
            &mut rt.state.history,
            &primary.id,
            &primary.name,
            if bounded.trim().is_empty() {
                "(terminal screen is empty)".to_string()
            } else {
                bounded
            },
        );
    }
    LoopControl::Continue
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal tool handler sharing explicit loop handles"
)]
fn handle_run_terminal_command(
    sessions: &Arc<Mutex<HashMap<Uuid, SessionAgentRuntime>>>,
    bus: &crate::events::EventBus,
    session_id: Uuid,
    exec_session_id: Uuid,
    my_gen: u64,
    cancel_flag: &AtomicBool,
    policy: &Policy,
    all_secrets: &[String],
    bridge: &dyn AgentHostBridge,
    timings: ExecTimings,
    primary: AgentToolCall,
) -> LoopControl {
    let command = primary
        .arguments
        .get("command")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let explanation = primary
        .arguments
        .get("explanation")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Proposed by assistant")
        .to_string();
    let model_impact = primary
        .arguments
        .get("impact")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let model_rollback = primary
        .arguments
        .get("rollback")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let eval = evaluate_agent_command(&command, policy);
    let impact = if eval.is_destructive_or_denied {
        eval.impact.clone()
    } else {
        model_impact.unwrap_or_else(|| eval.impact.clone())
    };
    let rollback = if eval.is_destructive_or_denied {
        eval.rollback.clone()
    } else {
        model_rollback.unwrap_or_else(|| eval.rollback.clone())
    };

    let (can_auto_run, cap_reached) = {
        let guard = sessions.lock().unwrap_or_else(|p| p.into_inner());
        let Some(rt) = guard.get(&session_id) else {
            return LoopControl::Stop;
        };
        if rt.turn_gen != my_gen {
            return LoopControl::Stop;
        }
        let cap = rt.state.consecutive_readonly_steps >= MAX_AUTO_READONLY_STEPS;
        (eval.auto_allowed && !cap, eval.auto_allowed && cap)
    };

    if can_auto_run {
        let step_id = {
            let mut guard = sessions.lock().unwrap_or_else(|p| p.into_inner());
            let Some(rt) = guard.get_mut(&session_id) else {
                return LoopControl::Stop;
            };
            if rt.turn_gen != my_gen {
                return LoopControl::Stop;
            }
            rt.state.consecutive_readonly_steps += 1;
            let entry = AgentEntry::new(AgentEntryKind::CommandStep {
                command: eval.command.clone(),
                status: CommandStepStatus::Running,
                exit_code: None,
                output_tail: String::new(),
                risk_tags: eval.risk_tags.clone(),
                risk_level: eval.risk_level.clone(),
            });
            let id = entry.id;
            rt.state.entries.push(entry);
            id
        };
        bus.emit(CoreEvent::AiControlUpdated);

        let outcome =
            execute_command_and_wait(bridge, exec_session_id, &eval.command, cancel_flag, timings);
        if cancel_flag.load(Ordering::SeqCst) || !is_active_gen(sessions, session_id, my_gen) {
            return LoopControl::Stop;
        }

        let mut extra_redactions = 0usize;
        let clean_out = redact_clean(&outcome.output_tail, all_secrets, &mut extra_redactions);
        let ui_tail = truncate_tail_chars(&clean_out, MAX_STEP_OUTPUT_TAIL_CHARS).to_string();
        let tool_payload = format_tool_exec_result(&eval.command, &outcome, &clean_out);

        let should_stop = {
            let mut guard = sessions.lock().unwrap_or_else(|p| p.into_inner());
            let Some(rt) = guard.get_mut(&session_id) else {
                return LoopControl::Stop;
            };
            if rt.turn_gen != my_gen {
                return LoopControl::Stop;
            }
            if let Some(ctx) = rt.state.context_summary.as_mut() {
                ctx.redacted_count += extra_redactions;
            }
            update_command_step(
                &mut rt.state.entries,
                step_id,
                None,
                outcome.status,
                outcome.exit_code,
                Some(ui_tail),
                Some(&eval),
            );
            push_tool_message(
                &mut rt.state.history,
                &primary.id,
                &primary.name,
                tool_payload,
            );
            if outcome.status == CommandStepStatus::InteractiveWait {
                rt.state.busy = false;
                rt.state
                    .entries
                    .push(AgentEntry::new(AgentEntryKind::Notice {
                        text: "Command is waiting for interactive input in the terminal."
                            .to_string(),
                        is_warning: true,
                    }));
                true
            } else {
                false
            }
        };
        bus.emit(CoreEvent::AiControlUpdated);
        if should_stop {
            LoopControl::Stop
        } else {
            LoopControl::Continue
        }
    } else {
        // Pause for explicit human approval (or insert-only block).
        let step_status = if eval.is_destructive_or_denied {
            CommandStepStatus::Blocked
        } else {
            CommandStepStatus::WaitingApproval
        };
        let reason = if cap_reached {
            format!(
                "Automatic read-only step limit ({MAX_AUTO_READONLY_STEPS}) reached — approve to continue."
            )
        } else {
            eval.reason.clone()
        };

        if let Ok(mut guard) = sessions.lock()
            && let Some(rt) = guard.get_mut(&session_id)
            && rt.turn_gen == my_gen
        {
            let entry = AgentEntry::new(AgentEntryKind::CommandStep {
                command: eval.command.clone(),
                status: step_status,
                exit_code: None,
                output_tail: String::new(),
                risk_tags: eval.risk_tags.clone(),
                risk_level: eval.risk_level.clone(),
            });
            rt.pending_step_entry_id = Some(entry.id);
            rt.state.entries.push(entry);
            rt.state.pending_approval = Some(PendingCommandApproval {
                id: Uuid::new_v4(),
                tool_call_id: primary.id,
                command: eval.command.clone(),
                editable_command: eval.command,
                explanation,
                impact,
                rollback,
                risk_tags: eval.risk_tags,
                risk_level: eval.risk_level,
                is_destructive_or_denied: eval.is_destructive_or_denied,
                reason,
            });
            rt.state.busy = false;
        }
        bus.emit(CoreEvent::AiControlUpdated);
        LoopControl::Stop
    }
}
