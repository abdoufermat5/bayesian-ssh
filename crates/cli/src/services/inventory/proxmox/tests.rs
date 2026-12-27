use super::*;
use crate::models::SourceKind;

#[test]
fn parses_cluster_resources_with_filters_and_tags() {
    let json = serde_json::json!({
        "data": [
            {
                "type": "qemu",
                "node": "pve01",
                "vmid": 100,
                "name": "web-01",
                "status": "running",
                "tags": "prod;frontend,linux"
            },
            {
                "type": "lxc",
                "node": "pve01",
                "vmid": 104,
                "name": "db-01",
                "status": "stopped",
                "tags": "db"
            },
            {
                "type": "qemu",
                "node": "pve02",
                "vmid": 200,
                "name": "worker-01",
                "status": "running"
            },
            {
                "type": "qemu",
                "node": "pve01",
                "vmid": 9000,
                "name": "ubuntu-template",
                "status": "stopped",
                "template": 1
            },
            {
                "type": "storage",
                "node": "pve01",
                "status": "available"
            }
        ]
    });

    let running_pve01 = parse_cluster_resources(&json, Some("pve01"), false);
    assert_eq!(running_pve01.len(), 1);
    assert_eq!(running_pve01[0].vmid, 100);
    assert_eq!(running_pve01[0].kind, PveGuestKind::Qemu);
    assert_eq!(running_pve01[0].tags, vec!["prod", "frontend", "linux"]);

    let all_nodes_incl_stopped = parse_cluster_resources(&json, None, true);
    assert_eq!(all_nodes_incl_stopped.len(), 3);
    assert_eq!(all_nodes_incl_stopped[1].kind, PveGuestKind::Lxc);
    assert_eq!(all_nodes_incl_stopped[2].node, "pve02");
}

#[test]
fn parses_lxc_interfaces_prefers_ipv4_and_falls_back_to_ipv6() {
    let with_v4 = serde_json::json!({
        "data": [
            { "name": "lo", "inet": "127.0.0.1/8", "inet6": "::1/128" },
            { "name": "eth0", "inet": "10.0.10.42/24", "inet6": "fe80::1/64" }
        ]
    });
    assert_eq!(
        parse_lxc_interfaces(&with_v4).as_deref(),
        Some("10.0.10.42")
    );

    let only_v6 = serde_json::json!({
        "data": [
            { "name": "lo", "inet": "127.0.0.1/8", "inet6": "::1/128" },
            { "name": "eth0", "inet6": "2001:db8::42/64" }
        ]
    });
    assert_eq!(
        parse_lxc_interfaces(&only_v6).as_deref(),
        Some("2001:db8::42")
    );

    let only_link_local = serde_json::json!({
        "data": [
            { "name": "eth0", "inet": "169.254.1.2/16", "inet6": "fe80::1/64" }
        ]
    });
    assert_eq!(parse_lxc_interfaces(&only_link_local), None);
}

#[test]
fn parses_qemu_agent_interfaces_skips_loopback() {
    let json = serde_json::json!({
        "data": {
            "result": [
                {
                    "name": "lo",
                    "ip-addresses": [
                        { "ip-address-type": "ipv4", "ip-address": "127.0.0.1" },
                        { "ip-address-type": "ipv6", "ip-address": "::1" }
                    ]
                },
                {
                    "name": "ens18",
                    "ip-addresses": [
                        { "ip-address-type": "ipv6", "ip-address": "fe80::abcd" },
                        { "ip-address-type": "ipv6", "ip-address": "2001:db8::99" },
                        { "ip-address-type": "ipv4", "ip-address": "192.168.1.55" }
                    ]
                }
            ]
        }
    });
    assert_eq!(
        parse_qemu_agent_interfaces(&json).as_deref(),
        Some("192.168.1.55")
    );
}

#[test]
fn proxmox_config_redacts_secrets_in_debug() {
    let cfg = ProxmoxConfig {
        endpoint: "https://pve01.local:8006".to_string(),
        token_id: Some("root@pam!bssh".to_string()),
        token_secret: Some("super-secret-token".to_string()),
        username: Some("root@pam".to_string()),
        password: Some("super-secret-pass".to_string()),
        node_filter: None,
        include_stopped: false,
        insecure_tls: true,
        default_user: Some("root".to_string()),
    };
    let rendered = format!("{cfg:?}");
    assert!(!rendered.contains("super-secret-token"));
    assert!(!rendered.contains("super-secret-pass"));
    assert!(rendered.contains("[REDACTED]"));
}

#[test]
fn proxmox_config_from_source_validates_auth() {
    let src = Source::new(
        "home-pve".to_string(),
        SourceKind::SshConfig,
        serde_json::json!({
            "endpoint": "https://pve01.local:8006/"
        }),
    );
    assert!(ProxmoxConfig::from_source(&src).is_err());

    let valid = Source::new(
        "home-pve".to_string(),
        SourceKind::SshConfig,
        serde_json::json!({
            "endpoint": "https://pve01.local:8006/",
            "token_id": "root@pam!bssh",
            "token_secret": "abc123",
            "include_stopped": true
        }),
    );
    let parsed = ProxmoxConfig::from_source(&valid).expect("valid config");
    assert_eq!(parsed.base_url(), "https://pve01.local:8006");
    assert!(parsed.include_stopped);
}
