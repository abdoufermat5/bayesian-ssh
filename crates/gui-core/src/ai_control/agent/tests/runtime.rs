//! Tests for human-priority pause, read-only step caps, reframing, and session model overrides.

use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::thread;
use std::time::Duration;

use bayesian_ssh::services::ai::policy as ai_policy;
use bayesian_ssh::services::ai::synthesis::{
    AgentMessage, AgentRole, AgentStreamEvent, AgentToolCall, LlmBackend, LlmProfile,
    make_profile_id,
};
use bayesian_ssh::services::ai::types::Profile;
use serde_json::json;
use uuid::Uuid;

use super::FakeHostBridge;
use crate::ai_control::AiControlPlane;
use crate::ai_control::agent::runner::{LlmStreamFn, run_agent_loop};
use crate::ai_control::agent::types::ExecTimings;
use crate::ai_control::agent::{
    AgentEntry, AgentEntryKind, AgentTarget, CommandStepStatus, MAX_AUTO_READONLY_STEPS,
    PendingCommandApproval, ResponseVerbosity, SessionAgentRuntime,
};

#[test]
fn human_priority_pause_stops_current_session_but_ignores_dedicated_other() {
    let plane = AiControlPlane::inert();
    let session_a = Uuid::new_v4();
    let session_b = Uuid::new_v4();

    {
        let mut guard = plane.agent_sessions.lock().unwrap();
        let rt_a = guard
            .entry(session_a)
            .or_insert_with(|| SessionAgentRuntime::new(session_a));
        rt_a.state.busy = true;
        rt_a.state.target = AgentTarget::CurrentSession;
        rt_a.state
            .entries
            .push(AgentEntry::new(AgentEntryKind::CommandStep {
                command: "tail -f /var/log/syslog".to_string(),
                status: CommandStepStatus::Running,
                exit_code: None,
                output_tail: String::new(),
                risk_tags: vec!["read".to_string()],
                risk_level: "low".to_string(),
            }));

        let rt_b = guard
            .entry(session_b)
            .or_insert_with(|| SessionAgentRuntime::new(session_b));
        rt_b.state.busy = true;
        rt_b.state.target = AgentTarget::DedicatedAgentSession(Some(Uuid::new_v4()));
    }

    assert!(plane.notify_human_keystroke(session_a));
    let st_a = plane.agent_session_state(session_a);
    assert!(!st_a.busy);
    assert!(st_a.paused_by_human);
    assert!(st_a.entries.iter().any(|e| matches!(
        &e.kind,
        AgentEntryKind::Notice { text, is_warning: true }
            if text.contains("because you typed")
    )));
    assert!(st_a.entries.iter().any(|e| matches!(
        &e.kind,
        AgentEntryKind::CommandStep {
            status: CommandStepStatus::Paused,
            ..
        }
    )));

    // Typing while the agent is only thinking/streaming (no Running command step) MUST NOT pause it.
    let session_c = Uuid::new_v4();
    {
        let mut guard = plane.agent_sessions.lock().unwrap();
        let rt_c = guard
            .entry(session_c)
            .or_insert_with(|| SessionAgentRuntime::new(session_c));
        rt_c.state.busy = true;
        rt_c.state.target = AgentTarget::CurrentSession;
        rt_c.state
            .entries
            .push(AgentEntry::new(AgentEntryKind::AssistantText {
                text: "Thinking…".to_string(),
                reasoning: String::new(),
                streaming: true,
                offline: false,
            }));
    }
    assert!(!plane.notify_human_keystroke(session_c));
    assert!(plane.agent_session_state(session_c).busy);

    // Typing in session_b does NOT pause rt_b because rt_b targets a separate dedicated session.
    assert!(!plane.notify_human_keystroke(session_b));
    assert!(plane.agent_session_state(session_b).busy);
}

#[test]
fn six_step_readonly_cap_pauses_on_seventh_command() {
    let plane = AiControlPlane::inert();
    let session_id = Uuid::new_v4();
    let operate = ai_policy::builtin_profile(Profile::Operate);
    let bridge = FakeHostBridge::new_auto(0, "ok-line\n");
    let call_counter = Arc::new(AtomicUsize::new(0));
    let counter_for_llm = Arc::clone(&call_counter);

    let mock_llm: Box<LlmStreamFn> = Box::new(move |_msgs, _tools, _opts, _cancel, on_event| {
        let n = counter_for_llm.fetch_add(1, Ordering::SeqCst) + 1;
        let tc = AgentToolCall {
            id: format!("tc-{n}"),
            name: "run_terminal_command".to_string(),
            arguments: json!({
                "command": format!("uptime # step {n}"),
                "explanation": format!("Read-only check {n}")
            }),
        };
        on_event(AgentStreamEvent::TextDelta(format!("Checking step {n}")));
        on_event(AgentStreamEvent::Done {
            full_text: format!("Checking step {n}"),
            tool_calls: vec![tc],
        });
        Ok(())
    });

    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut guard = plane.agent_sessions.lock().unwrap();
        let rt = guard
            .entry(session_id)
            .or_insert_with(|| SessionAgentRuntime::new(session_id));
        rt.turn_gen = 1;
        rt.state.busy = true;
        rt.state.history.push(AgentMessage {
            role: AgentRole::User,
            content: "check server health".to_string(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            tool_name: None,
        });
    }

    let fast_timings = ExecTimings {
        timeout: Duration::from_secs(2),
        poll_interval: Duration::from_millis(5),
        stability_window: Duration::from_millis(20),
    };

    run_agent_loop(
        &plane.agent_sessions,
        &plane.bus,
        session_id,
        session_id,
        1,
        &cancel,
        &operate,
        ResponseVerbosity::Concise,
        &[],
        &bridge,
        mock_llm.as_ref(),
        fast_timings,
    );

    let state = plane.agent_session_state(session_id);
    assert_eq!(bridge.sent_commands().len(), MAX_AUTO_READONLY_STEPS);
    assert_eq!(state.consecutive_readonly_steps, MAX_AUTO_READONLY_STEPS);
    assert!(!state.busy);
    let pending = state
        .pending_approval
        .expect("7th read-only command must pause for approval");
    assert!(pending.reason.contains("step limit"));
    assert!(!pending.is_destructive_or_denied);
}

#[test]
fn reframe_cancels_pending_approval_and_preserves_valid_tool_history() {
    let plane = AiControlPlane::inert();
    let session_id = Uuid::new_v4();
    {
        let mut guard = plane.agent_sessions.lock().unwrap();
        let rt = guard
            .entry(session_id)
            .or_insert_with(|| SessionAgentRuntime::new(session_id));
        rt.state.history.push(AgentMessage {
            role: AgentRole::Assistant,
            content: "Let me restart nginx.".to_string(),
            tool_calls: vec![AgentToolCall {
                id: "tc-restart".to_string(),
                name: "run_terminal_command".to_string(),
                arguments: json!({ "command": "systemctl restart nginx" }),
            }],
            tool_call_id: None,
            tool_name: None,
        });
        rt.state.pending_approval = Some(PendingCommandApproval {
            id: Uuid::new_v4(),
            tool_call_id: "tc-restart".to_string(),
            command: "systemctl restart nginx".to_string(),
            editable_command: "systemctl restart nginx".to_string(),
            explanation: "Restart nginx".to_string(),
            impact: "Restarts nginx".to_string(),
            rollback: "Start nginx".to_string(),
            risk_tags: vec!["service-change".to_string()],
            risk_level: "medium".to_string(),
            is_destructive_or_denied: false,
            reason: "Ask".to_string(),
        });
    }

    plane.reframe_pending_command(
        session_id,
        "Just check disk space instead without restarting anything".to_string(),
    );

    // Wait briefly for the offline reframe thread to finish.
    for _ in 0..40 {
        if !plane.agent_session_state(session_id).busy {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }

    let state = plane.agent_session_state(session_id);
    assert!(
        state
            .history
            .iter()
            .any(|m| m.role == AgentRole::Tool && m.tool_call_id.as_deref() == Some("tc-restart"))
    );
    assert!(
        state
            .entries
            .iter()
            .any(|e| matches!(&e.kind, AgentEntryKind::AssistantText { offline: true, .. }))
    );
}

#[test]
fn llm_backend_label_identifies_lm_studio() {
    let mut plane = AiControlPlane::inert();
    plane.llm_backend = Some(LlmBackend::OpenAiCompatible {
        endpoint: "http://127.0.0.1:1234/v1".to_string(),
        model: "qwen2.5-coder-7b".to_string(),
        api_key_env: String::new(),
    });
    assert_eq!(plane.llm_backend_label(), "LM Studio · qwen2.5-coder-7b");

    plane.cancel_synthesis();
    plane.cancel_models();
    let synth = plane.synthesis_state();
    assert!(!synth.synth_busy);
    assert!(!synth.models_busy);
    assert_eq!(synth.synth_gen, 1);
    assert_eq!(synth.models_gen, 1);
}

#[test]
fn per_session_model_override_is_isolated_and_falls_back_cleanly() {
    let mut plane = AiControlPlane::inert();
    let ollama = LlmProfile {
        id: make_profile_id("Local Ollama", "http://127.0.0.1:11434"),
        label: "Local Ollama".to_string(),
        backend: LlmBackend::Ollama {
            endpoint: "http://127.0.0.1:11434".to_string(),
            model: "llama3.2".to_string(),
        },
        models: vec!["llama3.2".to_string(), "qwen3:8b".to_string()],
    };
    let anthropic = LlmProfile {
        id: make_profile_id("Anthropic", "https://api.anthropic.com/v1"),
        label: "Anthropic".to_string(),
        backend: LlmBackend::Anthropic {
            endpoint: "https://api.anthropic.com/v1".to_string(),
            model: "claude-sonnet-4-5".to_string(),
            api_key_env: "ANTHROPIC_API_KEY".to_string(),
        },
        models: vec![
            "claude-sonnet-4-5".to_string(),
            "claude-opus-4-1".to_string(),
        ],
    };
    plane.llm_profiles = vec![ollama.clone(), anthropic.clone()];
    plane.active_llm_profile_id = Some(ollama.id.clone());
    plane.llm_backend = Some(ollama.backend.clone());

    let session_a = Uuid::new_v4();
    let session_b = Uuid::new_v4();
    let session_c = Uuid::new_v4();

    // Session A overrides both profile and model; Session B overrides model only; Session C uses global.
    plane.set_session_model_override(
        session_a,
        Some(anthropic.id.clone()),
        Some("claude-opus-4-1".to_string()),
    );
    plane.set_session_model_override(session_b, None, Some("qwen3:8b".to_string()));

    assert_eq!(
        plane.effective_backend_for_session(session_a),
        Some(anthropic.backend.with_model("claude-opus-4-1"))
    );
    assert_eq!(
        plane.effective_label_for_session(session_a),
        "Anthropic · claude-opus-4-1"
    );

    assert_eq!(
        plane.effective_backend_for_session(session_b),
        Some(ollama.backend.with_model("qwen3:8b"))
    );
    assert_eq!(
        plane.effective_label_for_session(session_b),
        "Local Ollama · qwen3:8b"
    );

    assert_eq!(
        plane.effective_backend_for_session(session_c),
        Some(ollama.backend.clone())
    );
    assert_eq!(
        plane.effective_label_for_session(session_c),
        "Local Ollama · llama3.2"
    );

    // Clearing thread messages preserves per-session model override.
    plane.clear_agent_session(session_a);
    let state_a = plane.agent_session_state(session_a);
    assert_eq!(
        state_a.profile_override_id.as_deref(),
        Some(anthropic.id.as_str())
    );
    assert_eq!(state_a.model_override.as_deref(), Some("claude-opus-4-1"));

    // Clearing override returns session A to the global active profile.
    plane.set_session_model_override(session_a, None, None);
    assert_eq!(
        plane.effective_backend_for_session(session_a),
        Some(ollama.backend.clone())
    );
    assert_eq!(
        plane.effective_label_for_session(session_a),
        "Local Ollama · llama3.2"
    );

    // Legacy fallback when no profiles exist.
    plane.llm_profiles.clear();
    plane.active_llm_profile_id = None;
    let legacy = LlmBackend::OpenAiCompatible {
        endpoint: "http://127.0.0.1:1234/v1".to_string(),
        model: "qwen2.5-coder-7b".to_string(),
        api_key_env: String::new(),
    };
    plane.llm_backend = Some(legacy.clone());
    assert_eq!(plane.effective_backend_for_session(session_c), Some(legacy));
    assert_eq!(
        plane.effective_label_for_session(session_c),
        "LM Studio · qwen2.5-coder-7b"
    );
}
