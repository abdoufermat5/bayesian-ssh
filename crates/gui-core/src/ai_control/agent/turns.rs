//! Starting new assistant turns and reframing declined commands with operator feedback.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread;

use bayesian_ssh::services::ai::synthesis::{AgentMessage, AgentRole};
use uuid::Uuid;

use super::context::{build_agent_context_prompt, build_agent_system_prompt};
use super::helpers::{
    collect_secrets, push_tool_message, redact_clean, update_command_step, upsert_system_message,
};
use super::offline::run_offline_turn;
use super::runner::{make_live_llm_runner, run_agent_loop};
use super::types::{
    AgentEntry, AgentEntryKind, AgentHostBridge, AgentTurnRequest, CommandStepStatus, ExecTimings,
    QuickAiAction, SessionAgentRuntime,
};
use crate::ai_control::AiControlPlane;
use crate::events::CoreEvent;
use crate::osc::ShellRunState;

impl AiControlPlane {
    /// Starts a streaming assistant turn for `req.session_id` on a dedicated background thread.
    pub fn start_agent_turn(&self, req: AgentTurnRequest, bridge: Arc<dyn AgentHostBridge>) {
        let policy = self.active_policy();
        let policy_profile = self.active_policy_profile_label(&policy);
        let backend = self.effective_backend_for_session(req.session_id);
        let extra_key = self.resolve_api_key_for_backend(backend.as_ref());
        let all_secrets =
            collect_secrets(&req.vault_secrets, extra_key.as_deref().map(String::as_str));

        let (context_prompt, mut context_summary) = build_agent_context_prompt(
            &req.host_label,
            req.cwd.as_deref(),
            req.selection.as_deref(),
            req.last_error_block.as_ref(),
            &req.visible_tail,
            req.shell_state,
            &req.vault_secrets,
            extra_key.as_deref().map(String::as_str),
        );

        let raw_prompt = if req.prompt.trim().is_empty() {
            req.action.default_prompt().to_string()
        } else {
            req.prompt.trim().to_string()
        };
        let mut prompt_redactions = 0usize;
        let redacted_prompt = redact_clean(&raw_prompt, &all_secrets, &mut prompt_redactions);
        context_summary.redacted_count += prompt_redactions;

        let session_id = req.session_id;
        let (my_gen, cancel_flag, exec_session_id, verbosity) = {
            let mut guard = self
                .agent_sessions
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let rt = guard
                .entry(session_id)
                .or_insert_with(|| SessionAgentRuntime::new(session_id));

            // Cancel any previous turn on this session cleanly.
            rt.cancel_flag.store(true, Ordering::SeqCst);
            let next_cancel = Arc::new(AtomicBool::new(false));
            rt.cancel_flag = Arc::clone(&next_cancel);
            rt.turn_gen = rt.turn_gen.wrapping_add(1);
            rt.bridge = Some(Arc::clone(&bridge));
            rt.vault_secrets = req.vault_secrets.clone();
            rt.host_label = req.host_label.clone();
            rt.pending_step_entry_id = None;

            // If a previous tool call was awaiting approval, close it cleanly so history stays valid.
            if let Some(prev_pending) = rt.state.pending_approval.take() {
                push_tool_message(
                    &mut rt.state.history,
                    &prev_pending.tool_call_id,
                    "run_terminal_command",
                    "Operator started a new request without executing this command.".to_string(),
                );
            }

            let system_prompt = build_agent_system_prompt(rt.state.verbosity, &policy_profile);
            upsert_system_message(&mut rt.state.history, system_prompt);

            let user_wire_content = format!(
                "[Action: {}]\n{}\n\n{}",
                req.action.label(),
                redacted_prompt,
                context_prompt
            );
            rt.state.history.push(AgentMessage {
                role: AgentRole::User,
                content: user_wire_content,
                tool_calls: Vec::new(),
                tool_call_id: None,
                tool_name: None,
            });
            rt.state
                .entries
                .push(AgentEntry::new(AgentEntryKind::UserPrompt {
                    text: redacted_prompt.clone(),
                    action: req.action,
                }));
            rt.state.context_summary = Some(context_summary);
            rt.state.busy = true;
            rt.state.paused_by_human = false;
            rt.state.consecutive_readonly_steps = 0;
            rt.state.last_error = None;

            (
                rt.turn_gen,
                next_cancel,
                rt.state.effective_exec_session_id(),
                rt.state.verbosity,
            )
        };
        self.bus.emit(CoreEvent::AiControlUpdated);

        let sessions = Arc::clone(&self.agent_sessions);
        let bus = self.bus.clone();

        let Some(backend) = backend else {
            // Honest offline heuristic turn (no network).
            let _ = thread::Builder::new()
                .name("bssh-ai-agent-offline".to_string())
                .spawn(move || {
                    run_offline_turn(
                        &sessions,
                        &bus,
                        session_id,
                        my_gen,
                        &cancel_flag,
                        &req,
                        &redacted_prompt,
                        &all_secrets,
                        &policy,
                    );
                });
            return;
        };

        let _ = thread::Builder::new()
            .name("bssh-ai-agent".to_string())
            .spawn(move || {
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
            });
    }

    /// Warp-style "Other / Reframe": cancels any pending command approval and feeds the
    /// operator's corrective feedback directly back into the assistant loop.
    pub fn reframe_pending_command(&self, session_id: Uuid, feedback: String) {
        let trimmed = feedback.trim();
        if trimmed.is_empty() {
            return;
        }
        let policy = self.active_policy();
        let backend = self.effective_backend_for_session(session_id);
        let extra_key = self.resolve_api_key_for_backend(backend.as_ref());

        let (
            my_gen,
            cancel_flag,
            exec_session_id,
            verbosity,
            bridge,
            all_secrets,
            redacted_feedback,
        ) = {
            let mut guard = self
                .agent_sessions
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let rt = guard
                .entry(session_id)
                .or_insert_with(|| SessionAgentRuntime::new(session_id));
            let secrets =
                collect_secrets(&rt.vault_secrets, extra_key.as_deref().map(String::as_str));
            let mut count = 0usize;
            let clean_feedback = redact_clean(trimmed, &secrets, &mut count);
            if let Some(ctx) = rt.state.context_summary.as_mut() {
                ctx.redacted_count += count;
            }

            if let Some(pending) = rt.state.pending_approval.take() {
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
                    format!(
                        "Operator declined `{}` and requested a different approach: {}",
                        pending.command, clean_feedback
                    ),
                );
            }

            rt.cancel_flag.store(true, Ordering::SeqCst);
            let next_cancel = Arc::new(AtomicBool::new(false));
            rt.cancel_flag = Arc::clone(&next_cancel);
            rt.turn_gen = rt.turn_gen.wrapping_add(1);
            rt.state.busy = true;
            rt.state.paused_by_human = false;
            rt.state.consecutive_readonly_steps = 0;
            rt.state.last_error = None;

            rt.state
                .entries
                .push(AgentEntry::new(AgentEntryKind::UserPrompt {
                    text: clean_feedback.clone(),
                    action: QuickAiAction::Ask,
                }));
            rt.state.history.push(AgentMessage {
                role: AgentRole::User,
                content: clean_feedback.clone(),
                tool_calls: Vec::new(),
                tool_call_id: None,
                tool_name: None,
            });

            (
                rt.turn_gen,
                next_cancel,
                rt.state.effective_exec_session_id(),
                rt.state.verbosity,
                rt.bridge.clone(),
                secrets,
                clean_feedback,
            )
        };
        self.bus.emit(CoreEvent::AiControlUpdated);

        let sessions = Arc::clone(&self.agent_sessions);
        let bus = self.bus.clone();

        let Some(backend) = backend else {
            let _ = thread::Builder::new()
                .name("bssh-ai-agent-reframe-offline".to_string())
                .spawn(move || {
                    let req = AgentTurnRequest {
                        session_id,
                        prompt: redacted_feedback.clone(),
                        action: QuickAiAction::GenerateCommand,
                        host_label: String::new(),
                        cwd: None,
                        selection: None,
                        last_error_block: None,
                        visible_tail: String::new(),
                        shell_state: ShellRunState::Idle,
                        vault_secrets: Vec::new(),
                    };
                    run_offline_turn(
                        &sessions,
                        &bus,
                        session_id,
                        my_gen,
                        &cancel_flag,
                        &req,
                        &redacted_feedback,
                        &all_secrets,
                        &policy,
                    );
                });
            return;
        };

        let Some(bridge) = bridge else {
            if let Ok(mut guard) = self.agent_sessions.lock()
                && let Some(rt) = guard.get_mut(&session_id)
            {
                rt.state.busy = false;
                rt.state.last_error = Some("No terminal bridge available".to_string());
            }
            self.bus.emit(CoreEvent::AiControlUpdated);
            return;
        };

        let _ = thread::Builder::new()
            .name("bssh-ai-agent-reframe".to_string())
            .spawn(move || {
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
            });
    }
}
