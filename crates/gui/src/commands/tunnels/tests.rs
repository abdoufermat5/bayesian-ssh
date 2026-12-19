use super::*;
use chrono::TimeZone;

#[test]
fn registry_enforces_cap_of_32_and_recovers_after_release() {
    let registry = TunnelRegistry::default();
    let mut ids = Vec::with_capacity(MAX_ACTIVE_TUNNELS);

    for _ in 0..MAX_ACTIVE_TUNNELS {
        let id = Uuid::new_v4();
        let state = registry.try_reserve(id).expect("slot should be available");
        assert_eq!(state, TunnelRuntimeState::Starting);
        ids.push(id);
    }
    assert_eq!(registry.active_count(), MAX_ACTIVE_TUNNELS);

    // 33rd tunnel must be refused with a clear cap error.
    let extra = Uuid::new_v4();
    let err = registry
        .try_reserve(extra)
        .expect_err("33rd active tunnel must fail");
    assert!(
        err.to_string().contains("32"),
        "error should mention cap 32, got: {err}"
    );

    // Duplicate start of an already-reserved tunnel is rejected.
    assert!(registry.try_reserve(ids[0]).is_err());

    // Marking one tunnel Failed frees its active cap slot.
    let failed = registry.set_failed(ids[0], "bind failed".into(), true);
    assert!(matches!(failed, TunnelRuntimeState::Failed { .. }));
    assert_eq!(registry.active_count(), MAX_ACTIVE_TUNNELS - 1);

    // Now reserving the 33rd tunnel succeeds.
    assert_eq!(
        registry
            .try_reserve(extra)
            .expect("slot freed after failure"),
        TunnelRuntimeState::Starting
    );
    assert_eq!(registry.active_count(), MAX_ACTIVE_TUNNELS);

    // Removing a tunnel frees its slot as well.
    let _ = registry.remove(extra);
    assert_eq!(registry.active_count(), MAX_ACTIVE_TUNNELS - 1);
}

#[test]
fn tunnel_status_event_serialization_matches_frontend_contract() {
    let tunnel_id = Uuid::parse_str("11111111-2222-3333-4444-555555555555").unwrap();
    let since = Utc.with_ymd_and_hms(2026, 11, 28, 20, 0, 0).unwrap();

    let cases = vec![
        (
            TunnelRuntimeState::Stopped,
            serde_json::json!({
                "tunnel_id": "11111111-2222-3333-4444-555555555555",
                "state": { "state": "stopped" }
            }),
        ),
        (
            TunnelRuntimeState::Starting,
            serde_json::json!({
                "tunnel_id": "11111111-2222-3333-4444-555555555555",
                "state": { "state": "starting" }
            }),
        ),
        (
            TunnelRuntimeState::Active {
                since,
                active_conns: 3,
            },
            serde_json::json!({
                "tunnel_id": "11111111-2222-3333-4444-555555555555",
                "state": {
                    "state": "active",
                    "since": "2026-11-28T20:00:00Z",
                    "active_conns": 3
                }
            }),
        ),
        (
            TunnelRuntimeState::Reconnecting {
                attempt: 2,
                next_retry_ms: 4000,
                last_error: "connection reset".into(),
            },
            serde_json::json!({
                "tunnel_id": "11111111-2222-3333-4444-555555555555",
                "state": {
                    "state": "reconnecting",
                    "attempt": 2,
                    "next_retry_ms": 4000,
                    "last_error": "connection reset"
                }
            }),
        ),
        (
            TunnelRuntimeState::Failed {
                reason: "address in use".into(),
                permanent: true,
            },
            serde_json::json!({
                "tunnel_id": "11111111-2222-3333-4444-555555555555",
                "state": {
                    "state": "failed",
                    "reason": "address in use",
                    "permanent": true
                }
            }),
        ),
    ];

    for (state, expected_json) in cases {
        let evt = TunnelStatusEvent {
            tunnel_id,
            state: state.clone(),
        };
        let actual = serde_json::to_value(&evt).unwrap();
        assert_eq!(actual, expected_json);
        let round_trip: TunnelStatusEvent = serde_json::from_value(actual).unwrap();
        assert_eq!(round_trip, evt);
    }
}

#[test]
fn remote_forward_argv_includes_exit_on_forward_failure_and_separator() {
    let mut conn = Connection::new(
        "staging".into(),
        "staging.example.com".into(),
        "ubuntu".into(),
        2222,
    );
    conn.bastion = Some("jump.corp".into());
    conn.bastion_user = Some("bastion".into());
    conn.use_kerberos = true;
    conn.key_path = Some("/home/u/.ssh/id_ed25519".into());

    let argv =
        build_remote_forward_argv(&conn, "0.0.0.0", 9000, "127.0.0.1", 3000, "strict", false);
    assert_eq!(
        argv,
        vec![
            "ssh",
            "-K",
            "-i",
            "/home/u/.ssh/id_ed25519",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "ExitOnForwardFailure=yes",
            "-o",
            "BatchMode=yes",
            "-J",
            "bastion@jump.corp",
            "-p",
            "2222",
            "-R",
            "0.0.0.0:9000:127.0.0.1:3000",
            "-N",
            "--",
            "ubuntu@staging.example.com",
        ]
    );

    let password_argv =
        build_remote_forward_argv(&conn, "0.0.0.0", 9000, "127.0.0.1", 3000, "strict", true);
    assert!(
        password_argv
            .windows(2)
            .any(|w| w == ["-o", "NumberOfPasswordPrompts=1"])
    );
    assert!(!password_argv.contains(&"BatchMode=yes".to_string()));
}

#[test]
fn payload_validation_handles_dynamic_and_rejects_invalid_inputs() {
    let conn_id = Uuid::new_v4();
    let dyn_payload = SaveTunnelPayload {
        id: None,
        name: "  socks  ".into(),
        connection_id: conn_id,
        kind: TunnelKind::Dynamic,
        bind_host: " 127.0.0.1 ".into(),
        bind_port: 1080,
        remote_host: Some("ignored".into()),
        remote_port: Some(80),
        auto_reconnect: true,
        description: Some("  proxy  ".into()),
    };
    let valid = validate_payload(dyn_payload).unwrap();
    assert_eq!(valid.name, "socks");
    assert_eq!(valid.bind_host, "127.0.0.1");
    assert_eq!(valid.remote_host, None);
    assert_eq!(valid.remote_port, None);
    assert_eq!(valid.description.as_deref(), Some("proxy"));

    let missing_remote = SaveTunnelPayload {
        id: None,
        name: "pg".into(),
        connection_id: conn_id,
        kind: TunnelKind::Local,
        bind_host: "127.0.0.1".into(),
        bind_port: 5432,
        remote_host: None,
        remote_port: Some(5432),
        auto_reconnect: false,
        description: None,
    };
    assert!(validate_payload(missing_remote).is_err());

    let zero_port = SaveTunnelPayload {
        id: None,
        name: "bad".into(),
        connection_id: conn_id,
        kind: TunnelKind::Dynamic,
        bind_host: "127.0.0.1".into(),
        bind_port: 0,
        remote_host: None,
        remote_port: None,
        auto_reconnect: false,
        description: None,
    };
    assert!(validate_payload(zero_port).is_err());
}

#[tokio::test]
async fn stop_all_async_cancels_every_registered_handle() {
    let registry = TunnelRegistry::default();
    let id = Uuid::new_v4();
    registry.try_reserve(id).unwrap();

    let (cancel_tx, cancel_rx) = oneshot::channel();
    let (stopped_tx, stopped_rx) = oneshot::channel();
    let task = tokio::spawn(async move {
        let _ = cancel_rx.await;
        let _ = stopped_tx.send(true);
    });
    registry.set_active(id, ForwardHandle::new(task, cancel_tx));
    assert_eq!(registry.active_count(), 1);

    let stopped = registry.stop_all_async().await;
    assert_eq!(stopped, vec![id]);
    assert_eq!(registry.active_count(), 0);
    assert!(stopped_rx.await.unwrap());
}
