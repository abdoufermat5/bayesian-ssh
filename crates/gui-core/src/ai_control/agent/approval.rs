//! Human approval, insert-only dismissal, edit re-evaluation, and command rejection.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread;

use anyhow::{Result, anyhow};
use uuid::Uuid;

use super::bridge::execute_command_and_wait;
use super::helpers::{
    collect_secrets, format_tool_exec_result, is_active_gen, push_tool_message, redact_clean,
    truncate_tail_chars, update_command_step,
};
use super::policy::evaluate_agent_command;
use super::runner::{make_live_llm_runner, run_agent_loop};
use super::types::{
    AgentEntry, AgentEntryKind, CommandEvaluation, CommandStepStatus, ExecTimings,
    MAX_STEP_OUTPUT_TAIL_CHARS,
};
use crate::ai_control::AiControlPlane;
use crate::events::CoreEvent;

impl AiControlPlane {
    /// Approves (or insert-only dismisses) the pending command for `session_id`.
    ///
    /// ALWAYS re-evaluates `edited_command` (or `editable_command`) via `ShellAnalyzer` +
    /// `DefaultPolicyEngine`. Refuses to execute if `is_destructive_or_denied` is true.
    pub fn approve_pending_command(
        &self,
        session_id: Uuid,
        edited_command: Option<String>,
        execute: bool,
    ) -> Result<CommandEvaluation> {
        let policy = self.active_policy();
        let backend = self.effective_backend_for_session(session_id);
        let extra_key = self.resolve_api_key_for_backend(backend.as_ref());

        let (pending, bridge, vault_secrets, step_entry_id) = {
            let guard = self
                .agent_sessions
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let rt = guard
                .get(&session_id)
                .ok_or_else(|| anyhow!("no assistant state for session {session_id}"))?;
            let pending =
                rt.state.pending_approval.clone().ok_or_else(|| {
                    anyhow!("no pending command approval for session {session_id}")
                })?;
            (
                pending,
                rt.bridge.clone(),
                rt.vault_secrets.clone(),
                rt.pending_step_entry_id,
            )
        };

        let final_cmd = edited_command
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| pending.editable_command.trim().to_string());

        let eval = evaluate_agent_command(&final_cmd, &policy);

        if execute && eval.is_destructive_or_denied {
            if let Ok(mut guard) = self.agent_sessions.lock()
                && let Some(rt) = guard.get_mut(&session_id)
            {
                if let Some(p) = rt.state.pending_approval.as_mut() {
                    p.editable_command = final_cmd.clone();
                    p.risk_tags = eval.risk_tags.clone();
                    p.risk_level = eval.risk_level.clone();
                    p.impact = eval.impact.clone();
                    p.rollback = eval.rollback.clone();
                    p.is_destructive_or_denied = true;
                    p.reason = eval.reason.clone();
                }
                if let Some(id) = step_entry_id {
                    update_command_step(
                        &mut rt.state.entries,
                        id,
                        Some(&final_cmd),
                        CommandStepStatus::Blocked,
                        None,
                        None,
                        Some(&eval),
                    );
                }
                rt.state
                    .entries
                    .push(AgentEntry::new(AgentEntryKind::Notice {
                        text: format!("Blocked execution (insert-only allowed): {}", eval.reason),
                        is_warning: true,
                    }));
            }
            self.bus.emit(CoreEvent::AiControlUpdated);
            return Err(anyhow!(
                "Command is destructive or denied by policy and cannot be executed: {}",
                eval.reason
            ));
        }

        if !execute {
            // Insert-only: dismiss approval without executing in PTY.
            if let Ok(mut guard) = self.agent_sessions.lock()
                && let Some(rt) = guard.get_mut(&session_id)
            {
                rt.state.pending_approval = None;
                rt.pending_step_entry_id = None;
                if let Some(id) = step_entry_id {
                    update_command_step(
                        &mut rt.state.entries,
                        id,
                        Some(&final_cmd),
                        CommandStepStatus::Cancelled,
                        None,
                        None,
                        Some(&eval),
                    );
                }
                push_tool_message(
                    &mut rt.state.history,
                    &pending.tool_call_id,
                    "run_terminal_command",
                    "Operator inserted command into terminal without executing via agent."
                        .to_string(),
                );
                rt.state
                    .entries
                    .push(AgentEntry::new(AgentEntryKind::Notice {
                        text: "Inserted command into terminal (not executed by assistant)."
                            .to_string(),
                        is_warning: false,
                    }));
            }
            self.bus.emit(CoreEvent::AiControlUpdated);
            return Ok(eval);
        }

        let bridge = bridge.ok_or_else(|| anyhow!("no terminal bridge attached for session"))?;
        let all_secrets = collect_secrets(&vault_secrets, extra_key.as_deref().map(String::as_str));

        let (my_gen, cancel_flag, exec_session_id, verbosity, active_step_id) = {
            let mut guard = self
                .agent_sessions
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let rt = guard
                .get_mut(&session_id)
                .ok_or_else(|| anyhow!("session {session_id} disappeared"))?;
            rt.cancel_flag.store(true, Ordering::SeqCst);
            let next_cancel = Arc::new(AtomicBool::new(false));
            rt.cancel_flag = Arc::clone(&next_cancel);
            rt.turn_gen = rt.turn_gen.wrapping_add(1);
            rt.state.pending_approval = None;
            rt.pending_step_entry_id = None;
            rt.state.busy = true;
            rt.state.paused_by_human = false;
            rt.state.consecutive_readonly_steps = 0;

            let step_id = if let Some(existing_id) = step_entry_id {
                update_command_step(
                    &mut rt.state.entries,
                    existing_id,
                    Some(&final_cmd),
                    CommandStepStatus::Running,
                    None,
                    None,
                    Some(&eval),
                );
                existing_id
            } else {
                let entry = AgentEntry::new(AgentEntryKind::CommandStep {
                    command: final_cmd.clone(),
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

            (
                rt.turn_gen,
                next_cancel,
                rt.state.effective_exec_session_id(),
                rt.state.verbosity,
                step_id,
            )
        };
        self.bus.emit(CoreEvent::AiControlUpdated);

        let sessions = Arc::clone(&self.agent_sessions);
        let bus = self.bus.clone();
        let tool_call_id = pending.tool_call_id;
        let eval_clone = eval.clone();

        let _ = thread::Builder::new()
            .name("bssh-ai-agent-approve".to_string())
            .spawn(move || {
                let outcome = execute_command_and_wait(
                    bridge.as_ref(),
                    exec_session_id,
                    &final_cmd,
                    &cancel_flag,
                    ExecTimings::default(),
                );
                if cancel_flag.load(Ordering::SeqCst) || !is_active_gen(&sessions, session_id, my_gen)
                {
                    return;
                }

                let mut extra_redactions = 0usize;
                let clean_out = redact_clean(&outcome.output_tail, &all_secrets, &mut extra_redactions);
                let ui_tail = truncate_tail_chars(&clean_out, MAX_STEP_OUTPUT_TAIL_CHARS).to_string();

                {
                    let mut guard = sessions.lock().unwrap_or_else(|p| p.into_inner());
                    if let Some(rt) = guard.get_mut(&session_id) {
                        if rt.turn_gen != my_gen {
                            return;
                        }
                        if let Some(ctx) = rt.state.context_summary.as_mut() {
                            ctx.redacted_count += extra_redactions;
                        }
                        update_command_step(
                            &mut rt.state.entries,
                            active_step_id,
                            None,
                            outcome.status,
                            outcome.exit_code,
                            Some(ui_tail),
                            Some(&eval_clone),
                        );

                        let tool_payload = format_tool_exec_result(&final_cmd, &outcome, &clean_out);
                        push_tool_message(
                            &mut rt.state.history,
                            &tool_call_id,
                            "run_terminal_command",
                            tool_payload,
                        );

                        if outcome.status == CommandStepStatus::InteractiveWait {
                            rt.state.busy = false;
                            rt.state.entries.push(AgentEntry::new(AgentEntryKind::Notice {
                                text: "Interactive command launched in terminal; waiting for direct input.".to_string(),
                                is_warning: false,
                            }));
                            drop(guard);
                            bus.emit(CoreEvent::AiControlUpdated);
                            return;
                        }
                        if backend.is_none() {
                            rt.state.busy = false;
                            drop(guard);
                            bus.emit(CoreEvent::AiControlUpdated);
                            return;
                        }
                    }
                }
                bus.emit(CoreEvent::AiControlUpdated);

                if let Some(backend) = backend {
                    let runner = make_live_llm_runner(backend);
                    run_agent_loop(
                        &sessions,
                        &bus,
                        session_id,
                        exec_session_id,
                        my_gen,
                        &cancel_flag,
                        &policy,
                        verbosity,
                        &all_secrets,
                        bridge.as_ref(),
                        runner.as_ref(),
                        ExecTimings::default(),
                    );
                }
            });

        Ok(eval)
    }

    /// Rejects and dismisses the current pending approval for `session_id` without reframing.
    pub fn reject_pending_command(&self, session_id: Uuid) {
        let mut changed = false;
        if let Ok(mut guard) = self.agent_sessions.lock()
            && let Some(rt) = guard.get_mut(&session_id)
            && let Some(pending) = rt.state.pending_approval.take()
        {
            if let Some(step_id) = rt.pending_step_entry_id.take() {
                update_command_step(
                    &mut rt.state.entries,
                    step_id,
                    None,
                    CommandStepStatus::Cancelled,
                    None,
                    None,
                    None,
                );
            }
            push_tool_message(
                &mut rt.state.history,
                &pending.tool_call_id,
                "run_terminal_command",
                "Operator rejected this command.".to_string(),
            );
            rt.state
                .entries
                .push(AgentEntry::new(AgentEntryKind::Notice {
                    text: "Command declined by operator.".to_string(),
                    is_warning: false,
                }));
            changed = true;
        }
        if changed {
            self.bus.emit(CoreEvent::AiControlUpdated);
        }
    }
}
