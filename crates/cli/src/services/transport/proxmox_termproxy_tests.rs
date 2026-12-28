use super::*;

#[test]
fn parses_node_lxc_and_qemu_uris() {
    let node = ProxmoxConsoleTarget::parse("pve://pve01/node").expect("node uri");
    assert_eq!(node.node, "pve01");
    assert_eq!(node.kind, PveGuestKind::Node);
    assert_eq!(node.vmid, None);
    assert_eq!(node.serial, None);
    assert_eq!(node.termproxy_path(), "nodes/pve01/termproxy");
    assert_eq!(node.websocket_path(), "nodes/pve01/vncwebsocket");

    let lxc = ProxmoxConsoleTarget::parse("pve://node01/lxc/104").expect("lxc uri");
    assert_eq!(lxc.node, "node01");
    assert_eq!(lxc.kind, PveGuestKind::Lxc);
    assert_eq!(lxc.vmid, Some(104));
    assert_eq!(lxc.serial, None);
    assert_eq!(lxc.termproxy_path(), "nodes/node01/lxc/104/termproxy");
    assert_eq!(lxc.websocket_path(), "nodes/node01/lxc/104/vncwebsocket");

    let qemu =
        ProxmoxConsoleTarget::parse("pve://node01/qemu/201?serial=serial0").expect("qemu uri");
    assert_eq!(qemu.node, "node01");
    assert_eq!(qemu.kind, PveGuestKind::Qemu);
    assert_eq!(qemu.vmid, Some(201));
    assert_eq!(qemu.serial.as_deref(), Some("serial0"));
    assert_eq!(qemu.termproxy_path(), "nodes/node01/qemu/201/termproxy");
    assert_eq!(qemu.websocket_path(), "nodes/node01/qemu/201/vncwebsocket");
}

#[test]
fn rejects_invalid_uris() {
    assert!(ProxmoxConsoleTarget::parse("ssh://node01/lxc/104").is_err());
    assert!(ProxmoxConsoleTarget::parse("pve://node01/vbox/104").is_err());
    assert!(ProxmoxConsoleTarget::parse("pve://node01/qemu/notanumber").is_err());
    assert!(ProxmoxConsoleTarget::parse("pve://node01/qemu").is_err());
    assert!(ProxmoxConsoleTarget::parse("pve://node01/node/104").is_err());
}

#[test]
fn applies_token_and_ticket_ws_auth_headers() {
    let mut token_headers = tokio_tungstenite::tungstenite::http::HeaderMap::new();
    apply_ws_auth_header(
        &ProxmoxAuth::ApiToken {
            header_value: "PVEAPIToken=root@pam!bssh=secret".to_string(),
        },
        &mut token_headers,
    );
    assert_eq!(
        token_headers
            .get("Authorization")
            .and_then(|v| v.to_str().ok()),
        Some("PVEAPIToken=root@pam!bssh=secret")
    );
    assert!(token_headers.get("Cookie").is_none());

    let mut ticket_headers = tokio_tungstenite::tungstenite::http::HeaderMap::new();
    apply_ws_auth_header(
        &ProxmoxAuth::Ticket {
            ticket: "PVE:ticket123".to_string(),
            csrf_token: "csrf".to_string(),
        },
        &mut ticket_headers,
    );
    assert_eq!(
        ticket_headers.get("Cookie").and_then(|v| v.to_str().ok()),
        Some("PVEAuthCookie=PVE:ticket123")
    );
    assert!(ticket_headers.get("Authorization").is_none());
}

#[test]
fn encodes_input_resize_and_keepalive_frames() {
    let input = encode_input_frame(b"ls -la\n");
    assert_eq!(input, b"0:7:ls -la\n");

    let binary_input = encode_input_frame(&[0x1b, b'[', b'A']);
    assert_eq!(binary_input, b"0:3:\x1b[A");

    assert_eq!(encode_resize_frame(120, 40), "1:120:40:");
    assert_eq!(KEEPALIVE_FRAME, "2");
}

#[test]
fn formats_and_validates_auth_handshake() {
    assert_eq!(
        format_auth_handshake("root@pam", "PVEVNC:abc=="),
        "root@pam:PVEVNC:abc==\n"
    );
    assert!(validate_auth_response(b"OK").is_ok());
    assert!(validate_auth_response(b"OK\n").is_ok());
    assert!(validate_auth_response(b"ERR invalid ticket").is_err());
}

#[test]
fn builds_tls_connector_from_policy() {
    let fp = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let pinned = tls::build_rustls_client_config(&tls::TlsPolicy::PinFingerprint(fp.to_string()));
    assert!(pinned.is_ok());

    let insecure = tls::build_rustls_client_config(&tls::TlsPolicy::Insecure);
    assert!(insecure.is_ok());
}

#[test]
fn parses_termproxy_ticket_string_or_int_port() {
    let json_str_port = serde_json::json!({
        "data": { "user": "root@pam", "ticket": "PVEVNC:xyz", "port": "5900" }
    });
    let tp = parse_termproxy_ticket(&json_str_port).expect("ticket");
    assert_eq!(tp.user, "root@pam");
    assert_eq!(tp.port, 5900);
    assert!(!format!("{tp:?}").contains("PVEVNC:xyz"));

    let json_num_port = serde_json::json!({
        "data": { "user": "root@pam", "ticket": "PVEVNC:123", "port": 5901 }
    });
    let tp2 = parse_termproxy_ticket(&json_num_port).expect("ticket");
    assert_eq!(tp2.port, 5901);
}
