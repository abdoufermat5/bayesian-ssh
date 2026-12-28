use uuid::Uuid;

use crate::app_core::{AppCore, ReplayEntry};

#[test]
fn send_input_active_respects_broadcast_and_prod_lock() {
    let mut core = AppCore::with_test_fixtures();
    let palette = core.palette();
    let active_id = core.active_session_id().expect("active session");
    assert_eq!(core.send_input_active(b"echo single\r\n"), 1);

    let active_snap = core
        .sessions
        .snapshot_grid(active_id, &palette)
        .expect("active snapshot");
    let active_text: String = active_snap
        .lines
        .iter()
        .map(|row| row.iter().map(|c| c.ch).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(active_text.contains("echo single"));

    core.set_broadcast_active(true);
    let dispatchable = core.broadcast.dispatchable_targets();
    assert_eq!(dispatchable.len(), 1);
    let sent_locked = core.send_input_active(b"uptime\r\n");
    assert_eq!(sent_locked, 1);

    let bastion_id = dispatchable[0];
    assert_ne!(bastion_id, active_id);
    let bastion_snap = core
        .sessions
        .snapshot_grid(bastion_id, &palette)
        .expect("bastion snapshot");
    let bastion_text: String = bastion_snap
        .lines
        .iter()
        .map(|row| row.iter().map(|c| c.ch).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(bastion_text.contains("uptime"));

    assert!(core.broadcast.unlock_prod("UNLOCK PROD"));
    assert_eq!(core.send_input_active(b"whoami\r\n"), 3);
}

#[test]
fn diagnose_last_error_redacts_secrets() {
    let core = AppCore::with_test_fixtures();
    let active_id = core.active_session_id().expect("active session");
    core.sessions.feed_output(
        active_id,
        b"\x1b]133;A\x07\x1b]133;B\x07psql postgres://admin:superSecretPw@db/app\x1b]133;C\x07Connection refused\n\x1b]133;D;2\x07",
    );

    let diag = core
        .diagnose_last_error(active_id)
        .expect("expected diagnosis result");
    assert_eq!(diag.root_cause, "Connection refused");
    assert!(diag.redactions_applied >= 1);
    assert!(!diag.explanation.contains("superSecretPw"));
    assert!(
        diag.suggested_fix
            .as_deref()
            .is_none_or(|fix| !fix.contains("superSecretPw"))
    );
}

#[test]
fn export_replay_runbook_writes_redacted_markdown() {
    let mut core = AppCore::with_test_fixtures();
    core.replays.push(ReplayEntry {
        id: Uuid::new_v4(),
        host: "staging-api".into(),
        recorded_at: "2026-12-27 10:00 UTC".into(),
        duration_secs: 60,
        pqc_signed: true,
        preview_lines: vec![
            "$ systemctl restart api".into(),
            "$ export DB_URL=postgres://svc:topSecretValue@db:5432/api".into(),
        ],
        cast_path: None,
    });
    let idx = core.replays.len() - 1;
    let tmp = tempfile::tempdir().expect("tempdir");

    let (path, runbook) = core
        .export_replay_runbook_to_dir(idx, tmp.path())
        .expect("export succeeds");
    assert!(path.exists());
    assert_eq!(path.extension().and_then(|e| e.to_str()), Some("md"));

    let written = std::fs::read_to_string(&path).expect("read exported runbook");
    assert!(written.contains("# Runbook: staging-api"));
    assert!(written.contains("systemctl restart api"));
    assert!(!written.contains("topSecretValue"));
    assert!(runbook.redactions_applied >= 1);
    assert_eq!(runbook.snippets.len(), 2);
}

#[test]
fn workspace_switch_impact_and_safe_teardown_isolate_active_operations() {
    let mut core = AppCore::with_test_fixtures();
    core.active_workspace = "prod-eu".to_string();

    for s in core.sessions.list_sessions() {
        core.sessions.set_session_workspace(s.id, "prod-eu");
    }

    core.set_broadcast_active(true);
    core.broadcast.unlock_prod("UNLOCK PROD");
    assert!(core.broadcast.is_prod_unlocked());

    let impact = core.inspect_workspace_switch_impact();
    assert!(impact.requires_confirmation());
    assert!(impact.active_broadcast);
    assert!(impact.pending_ai_proposals >= 1);
    assert!(impact.active_remote_sessions >= 1);
    assert!(!impact.summary_reasons().is_empty());

    let (prev, disarmed) = core.disarm_transient_state_for_switch("staging");
    assert_eq!(prev, "prod-eu");
    assert!(disarmed);
    assert_eq!(core.active_workspace, "staging");
    assert!(!core.is_broadcast_active());
    assert!(!core.broadcast.is_prod_unlocked());
    assert!(core.ai_proposals.is_empty());

    let sessions = core.sessions.list_sessions();
    assert!(
        !sessions.is_empty(),
        "live sessions must not be force-killed"
    );
    assert!(sessions.iter().all(|s| s.workspace == "prod-eu"));

    let closed = core.sessions.close_sessions_outside_workspace("staging");
    assert_eq!(closed.len(), sessions.len());
    assert!(core.sessions.list_sessions().is_empty());
}
