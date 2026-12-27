use super::audit::AuditFingerprint;
use super::*;
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::services::ai::audit;
#[cfg(unix)]
use bayesian_ssh::services::ai::control_client;
#[cfg(unix)]
use bayesian_ssh::services::ai::ipc::HandoffPayload;
use bayesian_ssh::services::ai::policy;
#[cfg(unix)]
use bayesian_ssh::services::ai::store::AiStore;
#[cfg(unix)]
use bayesian_ssh::services::ai::types::{
    AiEvent, ApprovalOutcome, ApprovalRequest, ApprovalSubject, Decision, Tier, ToolCall,
};
#[cfg(unix)]
use chrono::Utc;
#[cfg(unix)]
use std::time::Duration;

#[test]
fn command_sandbox_preview_classifies_read_write_destructive_and_redacts_secrets() {
    let observe = policy::builtin_profile(Profile::Observe);
    let operate = policy::builtin_profile(Profile::Operate);

    let ro = analyze_command_against_policy("systemctl status nginx", &observe);
    assert!(ro.is_read_only);
    assert_eq!(ro.verdict, "ALLOW");
    assert!(ro.risk_tags.iter().any(|t| t == "read"));

    let destructive = analyze_command_against_policy("sudo rm -rf /", &operate);
    assert!(!destructive.is_read_only);
    assert_eq!(destructive.verdict, "DENY");
    assert!(destructive.wrappers.iter().any(|w| w == "sudo"));

    let secret_read = analyze_command_against_policy("cat /etc/shadow", &observe);
    assert_eq!(secret_read.verdict, "DENY");

    let restart = analyze_command_against_policy("systemctl restart nginx", &operate);
    assert!(
        restart.verdict.starts_with("ASK"),
        "expected ASK, got: {} ({})",
        restart.verdict,
        restart.verdict_reason
    );

    let with_token = analyze_command_against_policy(
        "curl -H 'Authorization: Bearer ghp_abcdefghijklmnopqrstuvwxyz0123456789' https://api.example.com",
        &operate,
    );
    assert_ne!(with_token.redacted_command, with_token.command);
    assert!(!with_token.redactions.is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn live_ipc_subscriber_receives_handoffs_and_approves_requests_end_to_end() {
    use bayesian_ssh::services::ai::approval::{LocalBroker, RunInfo, serve_control};
    use bayesian_ssh::services::ai::types::ApprovalBroker;

    let tmp = tempfile::tempdir().unwrap();
    let ai_dir = tmp.path().join("ai");
    let run_id = "run-live-test-01".to_string();
    let sock = control_client::socket_path(&ai_dir, &run_id);

    let store = Arc::new(AiStore::open_in_memory().unwrap());
    let run_info = RunInfo {
        run_id: run_id.clone(),
        client: "Claude Code 2.1".to_string(),
        policy: "operate".to_string(),
        started_at: Utc::now().to_rfc3339(),
        on_behalf_of: "alice".to_string(),
        hosts: vec!["prod-web-01".to_string()],
    };
    let broker =
        Arc::new(LocalBroker::new(store, run_info.clone(), None, 15).without_notifications());
    let (events_tx, _) = tokio::sync::broadcast::channel::<AiEvent>(32);
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);

    let srv_broker = Arc::clone(&broker);
    let srv_events = events_tx.clone();
    let srv_handle = tokio::spawn(async move {
        let _ = serve_control(
            sock,
            run_info,
            srv_broker,
            srv_events,
            stop_rx,
            Arc::new(|_| Ok(())),
        )
        .await;
    });

    let bus = EventBus::new();
    let plane = AiControlPlane::start_with_dir(ai_dir.clone(), bus);

    // Wait up to 3s for the persistent subscriber to connect and send ClientMsg::Subscribe.
    let mut subscribed = false;
    for _ in 0..60 {
        if events_tx.receiver_count() > 0 && !plane.snapshot().runs.is_empty() {
            subscribed = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        subscribed,
        "AiControlPlane should subscribe to live control socket"
    );

    // 1. Push a real `handoff_session` event over IPC and verify immediate delivery.
    let payload = HandoffPayload {
        handoff_id: "handoff-42".to_string(),
        run_id: run_id.clone(),
        host: "prod-web-01".to_string(),
        summary: "Nginx worker OOMed; inspect journal before restart".to_string(),
        cwd: Some("/etc/nginx".to_string()),
        suggested_command: Some("journalctl -u nginx -n 50".to_string()),
        created_at: Utc::now().to_rfc3339(),
    };
    let _ = events_tx.send(AiEvent::Call {
        call: ToolCall {
            run_id: run_id.clone(),
            call_id: "call-h1".to_string(),
            tool: ToolName::HandoffSession,
            host: Some("prod-web-01".to_string()),
            command: payload.suggested_command.clone(),
            path: payload.cwd.clone(),
            args: serde_json::to_value(&payload).unwrap(),
        },
        decision: Decision::Allow {
            reason: "handoff".to_string(),
        },
    });

    let mut got_handoff = false;
    for _ in 0..40 {
        let snap = plane.snapshot();
        if snap.handoffs.iter().any(|h| h.handoff_id == "handoff-42") {
            got_handoff = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        got_handoff,
        "expected pushed HandoffPayload in LiveAiSnapshot"
    );

    // 2. Submit a real pending ApprovalRequest and approve it via `decide_live_approval`.
    let req = ApprovalRequest {
        request_id: "req-99".to_string(),
        run_id: run_id.clone(),
        client: "Claude Code 2.1".to_string(),
        tier: Tier::OutOfBand,
        subject: ApprovalSubject::Call {
            call: ToolCall {
                run_id: run_id.clone(),
                call_id: "call-r1".to_string(),
                tool: ToolName::Service,
                host: Some("prod-web-01".to_string()),
                command: Some("systemctl restart nginx".to_string()),
                path: None,
                args: serde_json::json!({ "unit": "nginx", "action": "restart" }),
            },
            analysis: None,
        },
        created_at: Utc::now().to_rfc3339(),
        expires_at: (Utc::now() + chrono::Duration::minutes(5)).to_rfc3339(),
        reason: "service restart requires human sign-off".to_string(),
    };
    let req_broker = Arc::clone(&broker);
    let outcome_task = tokio::spawn(async move { req_broker.request(req).await });

    let mut approval_sock = None;
    for _ in 0..40 {
        if let Some(a) = plane
            .snapshot()
            .approvals
            .into_iter()
            .find(|a| a.request_id == "req-99")
        {
            approval_sock = Some(a.socket_path);
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let approval_sock = approval_sock.expect("expected live approval in snapshot");

    // Decide on a blocking thread so `run_control_io`'s nested runtime doesn't clash with #[tokio::test].
    let decide_res = tokio::task::spawn_blocking(move || {
        plane.decide_live_approval(approval_sock, "req-99".to_string(), true, None)
    })
    .await
    .unwrap();
    assert!(decide_res.is_ok(), "decide failed: {decide_res:?}");

    let outcome = outcome_task.await.unwrap().unwrap();
    assert!(
        matches!(outcome, ApprovalOutcome::Approved { .. }),
        "expected Approved outcome, got {outcome:?}"
    );

    let _ = stop_tx.send(true);
    let _ = srv_handle.await;
}

#[test]
fn audit_fingerprint_detects_log_growth_and_key_changes() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = AppConfig {
        database_path: dir.path().join("env").join("bssh.db"),
        ..Default::default()
    };
    let audit_dir = audit::audit_dir(&cfg);
    std::fs::create_dir_all(&audit_dir).unwrap();

    let fp_empty = AuditFingerprint::capture(&cfg);
    assert!(fp_empty.events.is_none());

    std::fs::write(audit_dir.join("events.jsonl"), "{}\n").unwrap();
    let fp_one = AuditFingerprint::capture(&cfg);
    assert_ne!(fp_empty, fp_one);
    assert_eq!(fp_one, AuditFingerprint::capture(&cfg));

    std::fs::write(audit_dir.join("events.jsonl"), "{}\n{}\n").unwrap();
    let fp_two = AuditFingerprint::capture(&cfg);
    assert_ne!(fp_one, fp_two);
}
