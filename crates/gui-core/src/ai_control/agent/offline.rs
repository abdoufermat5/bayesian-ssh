//! Zero-network offline heuristic assistant turn fallback.

use std::collections::HashMap;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use bayesian_ssh::services::ai::synthesis::{
    AgentMessage, AgentRole, CommandSynthRequest, ErrorDiagnosisRequest,
    diagnose_offline_heuristics, synthesize_command_offline,
};
use bayesian_ssh::services::ai::types::Policy;
use uuid::Uuid;

use super::helpers::is_active_gen;
use super::policy::evaluate_agent_command;
use super::types::{
    AgentEntry, AgentEntryKind, AgentTurnRequest, CommandStepStatus, PendingCommandApproval,
    QuickAiAction, SessionAgentRuntime,
};
use crate::events::CoreEvent;

#[expect(
    clippy::too_many_arguments,
    reason = "Internal offline fallback runner sharing session context"
)]
pub(super) fn run_offline_turn(
    sessions: &Arc<Mutex<HashMap<Uuid, SessionAgentRuntime>>>,
    bus: &crate::events::EventBus,
    session_id: Uuid,
    my_gen: u64,
    cancel_flag: &AtomicBool,
    req: &AgentTurnRequest,
    redacted_prompt: &str,
    all_secrets: &[String],
    policy: &Policy,
) {
    if cancel_flag.load(Ordering::SeqCst) || !is_active_gen(sessions, session_id, my_gen) {
        return;
    }

    let (reply_text, suggested_cmd, explanation) = if req.action == QuickAiAction::FixLastError
        && let Some(block) = &req.last_error_block
    {
        let diag_req = ErrorDiagnosisRequest {
            command: block.command.clone(),
            exit_code: block.exit_code.unwrap_or(1),
            cwd: block.cwd.clone().or_else(|| req.cwd.clone()),
            host_os: None,
            host_kind: Some(req.host_label.clone()),
            output_tail: block.output_tail.clone(),
        };
        let diag = diagnose_offline_heuristics(&diag_req, all_secrets);
        let text = format!(
            "**Summary (offline heuristic):** {}\n\n{}\n\n**Next action:** {}",
            diag.root_cause,
            diag.explanation,
            diag.suggested_fix
                .as_deref()
                .map(|c| format!("Review and run `{c}` below, or configure an LLM provider in Settings for deeper analysis."))
                .unwrap_or_else(|| "Configure an LLM provider in Settings -> AI & LLM for full interactive diagnosis.".to_string())
        );
        (text, diag.suggested_fix, diag.explanation)
    } else {
        let synth_req = CommandSynthRequest {
            intent: redacted_prompt.to_string(),
            host_os: None,
            cwd: req.cwd.clone(),
        };
        let synth = synthesize_command_offline(&synth_req, all_secrets);
        let has_cmd = !synth.command.trim().is_empty();
        let text = format!(
            "**Summary (offline heuristic):** {}\n\n**Next action:** {}",
            synth.explanation,
            if has_cmd {
                "Review the suggested command below (or configure an LLM provider in Settings -> AI & LLM for streaming assistance)."
            } else {
                "Configure an LLM provider in Settings -> AI & LLM for full conversational assistance."
            }
        );
        (text, has_cmd.then_some(synth.command), synth.explanation)
    };

    if let Ok(mut guard) = sessions.lock()
        && let Some(rt) = guard.get_mut(&session_id)
        && rt.turn_gen == my_gen
    {
        rt.state
            .entries
            .push(AgentEntry::new(AgentEntryKind::AssistantText {
                text: reply_text.clone(),
                reasoning: String::new(),
                streaming: false,
                offline: true,
            }));
        rt.state.history.push(AgentMessage {
            role: AgentRole::Assistant,
            content: reply_text,
            tool_calls: Vec::new(),
            tool_call_id: None,
            tool_name: None,
        });

        if let Some(cmd) = suggested_cmd {
            let eval = evaluate_agent_command(&cmd, policy);
            let status = if eval.is_destructive_or_denied {
                CommandStepStatus::Blocked
            } else {
                CommandStepStatus::WaitingApproval
            };
            let entry = AgentEntry::new(AgentEntryKind::CommandStep {
                command: eval.command.clone(),
                status,
                exit_code: None,
                output_tail: String::new(),
                risk_tags: eval.risk_tags.clone(),
                risk_level: eval.risk_level.clone(),
            });
            rt.pending_step_entry_id = Some(entry.id);
            rt.state.entries.push(entry);
            rt.state.pending_approval = Some(PendingCommandApproval {
                id: Uuid::new_v4(),
                tool_call_id: format!("offline-{}", Uuid::new_v4()),
                command: eval.command.clone(),
                editable_command: eval.command,
                explanation,
                impact: eval.impact,
                rollback: eval.rollback,
                risk_tags: eval.risk_tags,
                risk_level: eval.risk_level,
                is_destructive_or_denied: eval.is_destructive_or_denied,
                reason: eval.reason,
            });
        }
        rt.state.busy = false;
    }
    bus.emit(CoreEvent::AiControlUpdated);
}
