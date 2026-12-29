//! Tests for command risk gating, approval re-evaluation, fallback parsing, redaction, and Markdown export.

use std::sync::Arc;

use bayesian_ssh::services::ai::policy as ai_policy;
use bayesian_ssh::services::ai::types::Profile;
use uuid::Uuid;

use super::FakeHostBridge;
use crate::ai_control::AiControlPlane;
use crate::ai_control::agent::{
    AgentContextSummary, AgentEntry, AgentEntryKind, AgentTarget, CommandStepStatus,
    PendingCommandApproval, QuickAiAction, ResponseVerbosity, SessionAgentRuntime,
    build_agent_context_prompt, evaluate_agent_command, extract_fallback_tool_call,
};
use crate::osc::ShellRunState;

#[test]
fn risk_gate_classifies_readonly_write_interactive_and_destructive_deny() {
    let operate = ai_policy::builtin_profile(Profile::Operate);
    let observe = ai_policy::builtin_profile(Profile::Observe);

    // Read-only safe command -> auto-allowed
    let ro = evaluate_agent_command("systemctl status nginx --no-pager", &operate);
    assert!(ro.is_read_only);
    assert!(ro.auto_allowed);
    assert!(!ro.is_destructive_or_denied);
    assert_eq!(ro.risk_level, "low");

    // Interactive command -> never auto-allowed even if read-like
    let top = evaluate_agent_command("htop", &operate);
    assert!(top.is_interactive);
    assert!(!top.auto_allowed);

    // Service change under Operate -> requires approval, NOT destructive/denied
    let restart = evaluate_agent_command("systemctl restart nginx", &operate);
    assert!(!restart.is_read_only);
    assert!(!restart.auto_allowed);
    assert!(!restart.is_destructive_or_denied);
    assert!(restart.risk_tags.iter().any(|t| t == "service-change"));

    // Service change under Observe -> denied by policy!
    let observe_write = evaluate_agent_command("systemctl restart nginx", &observe);
    assert!(observe_write.is_destructive_or_denied);
    assert!(!observe_write.auto_allowed);

    // Destructive command -> hard block even under Operate
    let nuke = evaluate_agent_command("rm -rf /", &operate);
    assert!(nuke.is_destructive_or_denied);
    assert!(!nuke.auto_allowed);
    assert_eq!(nuke.risk_level, "high");

    // Denied path (/etc/shadow) -> hard block
    let shadow = evaluate_agent_command("cat /etc/shadow", &operate);
    assert!(shadow.is_destructive_or_denied);
    assert!(!shadow.auto_allowed);
}

#[test]
fn approve_pending_command_hard_blocks_destructive_and_re_evaluates_edits() {
    let mut plane = AiControlPlane::inert();
    plane.resolved_policies.insert(
        "default".to_string(),
        ai_policy::builtin_profile(Profile::Operate),
    );
    let session_id = Uuid::new_v4();
    let bridge = Arc::new(FakeHostBridge::new_auto(0, "ok"));

    // Seed a safe-looking Write pending approval ("mkdir /tmp/demo").
    {
        let mut guard = plane.agent_sessions.lock().unwrap();
        let rt = guard
            .entry(session_id)
            .or_insert_with(|| SessionAgentRuntime::new(session_id));
        rt.bridge = Some(bridge.clone());
        rt.state.pending_approval = Some(PendingCommandApproval {
            id: Uuid::new_v4(),
            tool_call_id: "tc-1".to_string(),
            command: "mkdir /tmp/demo".to_string(),
            editable_command: "mkdir /tmp/demo".to_string(),
            explanation: "Create temp directory".to_string(),
            impact: "Creates a folder".to_string(),
            rollback: "rmdir /tmp/demo".to_string(),
            risk_tags: vec!["write".to_string()],
            risk_level: "medium".to_string(),
            is_destructive_or_denied: false,
            reason: "Ask".to_string(),
        });
    }

    // Editing the pending command into a destructive command MUST be caught & refused on execute!
    let err = plane
        .approve_pending_command(session_id, Some("rm -rf /".to_string()), true)
        .expect_err("destructive edited command must be blocked from execution");
    assert!(err.to_string().contains("destructive or denied"));
    assert!(bridge.sent_commands().is_empty());

    let state = plane.agent_session_state(session_id);
    assert!(
        state
            .pending_approval
            .as_ref()
            .is_some_and(|p| p.is_destructive_or_denied)
    );

    // Insert-only (`execute: false`) is allowed even when destructive/denied!
    let eval = plane
        .approve_pending_command(session_id, Some("rm -rf /".to_string()), false)
        .expect("insert-only should succeed without executing");
    assert!(eval.is_destructive_or_denied);
    assert!(bridge.sent_commands().is_empty());
    assert!(
        plane
            .agent_session_state(session_id)
            .pending_approval
            .is_none()
    );
}

#[test]
fn fallback_json_parser_handles_fenced_plain_and_tool_shapes() {
    let fenced = "Here is the diagnostic command:\n```json\n{\"command\": \"df -hT\", \"explanation\": \"Check disk usage\"}\n```";
    let tc = extract_fallback_tool_call(fenced).expect("should parse fenced command JSON");
    assert_eq!(tc.name, "run_terminal_command");
    assert_eq!(tc.arguments["command"], "df -hT");

    let explicit = r#"{"tool": "read_terminal_screen", "arguments": {"lines": 40}}"#;
    let tc2 = extract_fallback_tool_call(explicit).expect("should parse explicit tool JSON");
    assert_eq!(tc2.name, "read_terminal_screen");
    assert_eq!(tc2.arguments["lines"], 40);

    let prose = "No JSON tool call here, just a plain explanation.";
    assert!(extract_fallback_tool_call(prose).is_none());

    let empty_cmd = r#"{"command": "   ", "explanation": "bad"}"#;
    assert!(extract_fallback_tool_call(empty_cmd).is_none());
}

#[test]
fn context_builder_redacts_vault_secrets_and_active_byok_key() {
    let vault = vec!["super-vault-secret-999".to_string()];
    let byok = Some("sk-live-secret-byok-key-1234567890");
    let (prompt, summary) = build_agent_context_prompt(
        "prod-web-01",
        Some("/etc/nginx"),
        Some("TOKEN=super-vault-secret-999 and key sk-live-secret-byok-key-1234567890"),
        None,
        "normal output",
        ShellRunState::Prompt,
        &vault,
        byok,
    );
    assert_eq!(summary.source, "selection");
    assert!(summary.redacted_count >= 2);
    assert!(!prompt.contains("super-vault-secret-999"));
    assert!(!prompt.contains("sk-live-secret-byok-key-1234567890"));
}

#[test]
fn cross_session_isolation_and_markdown_export() {
    let plane = AiControlPlane::inert();
    let session_1 = Uuid::new_v4();
    let session_2 = Uuid::new_v4();

    plane.set_agent_verbosity(session_1, ResponseVerbosity::Detailed);
    plane.set_agent_target(
        session_2,
        AgentTarget::DedicatedAgentSession(Some(session_1)),
    );

    {
        let mut guard = plane.agent_sessions.lock().unwrap();
        let rt1 = guard.get_mut(&session_1).unwrap();
        rt1.state.context_summary = Some(AgentContextSummary {
            host_label: "prod-db-01".to_string(),
            cwd: Some("/var/lib/postgresql".to_string()),
            source: "OSC 133 error".to_string(),
            redacted_count: 1,
            shell_state: ShellRunState::Prompt,
        });
        rt1.state
            .entries
            .push(AgentEntry::new(AgentEntryKind::UserPrompt {
                text: "Why did postgres fail?".to_string(),
                action: QuickAiAction::FixLastError,
            }));
        rt1.state
            .entries
            .push(AgentEntry::new(AgentEntryKind::AssistantText {
                text: "**Summary:** Disk full on /var.".to_string(),
                reasoning: "Checked df output".to_string(),
                streaming: false,
                offline: false,
            }));
        rt1.state
            .entries
            .push(AgentEntry::new(AgentEntryKind::CommandStep {
                command: "df -h /var".to_string(),
                status: CommandStepStatus::Completed,
                exit_code: Some(0),
                output_tail: "/dev/sda1 100% /var".to_string(),
                risk_tags: vec!["read".to_string()],
                risk_level: "low".to_string(),
            }));
    }

    // Session 2 must NOT see any of session 1's entries or settings.
    let s1 = plane.agent_session_state(session_1);
    let s2 = plane.agent_session_state(session_2);
    assert_eq!(s1.entries.len(), 3);
    assert!(s2.entries.is_empty());
    assert_eq!(s1.verbosity, ResponseVerbosity::Detailed);
    assert_eq!(s2.verbosity, ResponseVerbosity::Concise);

    let md = plane.export_thread_markdown(session_1);
    assert!(md.contains("prod-db-01"));
    assert!(md.contains("Why did postgres fail?"));
    assert!(md.contains("```sh\ndf -h /var\n```"));
    assert!(md.contains("<summary>Reasoning</summary>"));
    assert!(
        !plane
            .export_thread_markdown(session_2)
            .contains("prod-db-01")
    );
}
