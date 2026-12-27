use super::super::ip_filter::{parse_cloud_init_ipconfigs, select_best_ip};
use super::client::{build_node_discovered_host, build_vm_discovered_host};
use super::*;
use crate::models::SourceKind;

fn sample_config() -> ProxmoxConfig {
    ProxmoxConfig {
        endpoint: "https://pve01.local:8006".to_string(),
        fallback_endpoints: vec!["https://pve02.local:8006".to_string()],
        token_id: Some("root@pam!bssh".to_string()),
        token_secret: Some("super-secret-token".to_string()),
        username: None,
        password: None,
        node_filter: None,
        include_stopped: true,
        insecure_tls: false,
        tls_policy: TlsPolicy::Verify,
        preferred_cidr: None,
        preferred_interface: None,
        jump_via_hypervisor: false,
        default_user: Some("root".to_string()),
    }
}

#[test]
fn parses_cluster_status_name_and_node_ips() {
    let json = serde_json::json!({
        "data": [
            { "type": "cluster", "name": "homelab" },
            { "type": "node", "name": "pve01", "ip": "10.0.0.10" },
            { "type": "node", "name": "pve02", "ip": "10.0.0.11" }
        ]
    });

    let info = parse_cluster_status(&json);
    assert_eq!(info.cluster_name.as_deref(), Some("homelab"));
    assert_eq!(
        info.node_ips.get("pve01").map(String::as_str),
        Some("10.0.0.10")
    );
    assert_eq!(
        info.node_ips.get("pve02").map(String::as_str),
        Some("10.0.0.11")
    );
}

#[test]
fn parses_cluster_nodes_from_resources_and_nodes_endpoints() {
    let resources_json = serde_json::json!({
        "data": [
            {
                "type": "node",
                "id": "node/pve01",
                "node": "pve01",
                "status": "online",
                "maxcpu": 16,
                "maxmem": 68719476736_u64
            },
            {
                "type": "node",
                "id": "node/pve02",
                "status": "offline",
                "maxcpu": 8.0,
                "maxmem": 34359738368_u64
            },
            {
                "type": "qemu",
                "node": "pve01",
                "vmid": 100
            }
        ]
    });

    let all = parse_cluster_nodes(&resources_json, None);
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].node, "pve01");
    assert_eq!(all[0].status, "online");
    assert_eq!(all[0].cpus, Some(16));
    assert_eq!(all[0].memory_mb, Some(65536));
    assert_eq!(all[1].node, "pve02");
    assert_eq!(all[1].cpus, Some(8));
    assert_eq!(all[1].memory_mb, Some(32768));

    let filtered = parse_cluster_nodes(&resources_json, Some("PVE01"));
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].node, "pve01");

    let nodes_json = serde_json::json!({
        "data": [
            { "node": "pve03", "status": "online", "maxcpu": 4, "maxmem": 17179869184_u64 }
        ]
    });
    let fallback = parse_cluster_nodes(&nodes_json, None);
    assert_eq!(fallback.len(), 1);
    assert_eq!(fallback[0].node, "pve03");
    assert_eq!(fallback[0].memory_mb, Some(16384));
}

#[test]
fn parses_cluster_resources_with_filters_pool_resources_and_tags() {
    let json = serde_json::json!({
        "data": [
            {
                "type": "qemu",
                "node": "pve01",
                "vmid": 100,
                "name": "web-01",
                "status": "running",
                "pool": "production",
                "maxcpu": 4,
                "maxmem": 8589934592_u64,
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
                "type": "node",
                "node": "pve01",
                "status": "online"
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
    assert_eq!(running_pve01[0].pool.as_deref(), Some("production"));
    assert_eq!(running_pve01[0].cpus, Some(4));
    assert_eq!(running_pve01[0].memory_mb, Some(8192));
    assert_eq!(running_pve01[0].tags, vec!["prod", "frontend", "linux"]);

    let all_nodes_incl_stopped = parse_cluster_resources(&json, None, true);
    assert_eq!(all_nodes_incl_stopped.len(), 3);
    assert_eq!(all_nodes_incl_stopped[1].kind, PveGuestKind::Lxc);
    assert_eq!(all_nodes_incl_stopped[2].node, "pve02");
}

#[test]
fn builds_stable_migration_proof_discovered_hosts() {
    let mut cfg = sample_config();
    cfg.jump_via_hypervisor = true;

    let mut status = ClusterStatusInfo {
        cluster_name: Some("homelab".to_string()),
        ..Default::default()
    };
    status
        .node_ips
        .insert("pve01".to_string(), "10.0.0.10".to_string());

    let node = ClusterNodeResource {
        node: "pve01".to_string(),
        status: "online".to_string(),
        cpus: Some(16),
        memory_mb: Some(65536),
    };
    let node_host = build_node_discovered_host(&cfg, &node, &status, Some("fallback.local"));
    assert_eq!(node_host.external_id, "node:pve01");
    assert_eq!(node_host.host, "10.0.0.10");
    assert_eq!(node_host.console_uri.as_deref(), Some("pve://pve01/node"));
    assert!(node_host.tags.contains(&"proxmox".to_string()));
    assert!(node_host.tags.contains(&"node".to_string()));
    assert!(node_host.tags.contains(&"cluster:homelab".to_string()));
    let node_meta = node_host.provider_meta.expect("node meta");
    assert_eq!(node_meta.resource_kind.as_deref(), Some("node"));
    assert_eq!(node_meta.node_host.as_deref(), Some("10.0.0.10"));
    assert!(!node_meta.jump_via_hypervisor);

    let vm = ClusterVmResource {
        node: "pve01".to_string(),
        kind: PveGuestKind::Qemu,
        vmid: 104,
        name: "app-01".to_string(),
        status: "running".to_string(),
        tags: vec!["web".to_string()],
        pool: Some("apps".to_string()),
        cpus: Some(4),
        memory_mb: Some(4096),
        template: false,
    };

    let vm_with_ip =
        build_vm_discovered_host(&cfg, &vm, Some("10.1.0.50".to_string()), &status, None);
    assert_eq!(vm_with_ip.external_id, "qemu:104");
    assert_eq!(vm_with_ip.host, "10.1.0.50");
    assert_eq!(
        vm_with_ip.console_uri.as_deref(),
        Some("pve://pve01/qemu/104")
    );
    assert!(vm_with_ip.tags.contains(&"pool:apps".to_string()));
    assert!(vm_with_ip.tags.contains(&"cluster:homelab".to_string()));
    let vm_meta = vm_with_ip.provider_meta.expect("vm meta");
    assert_eq!(vm_meta.pool.as_deref(), Some("apps"));
    assert_eq!(vm_meta.cpus, Some(4));
    assert_eq!(vm_meta.memory_mb, Some(4096));
    assert_eq!(vm_meta.node_host.as_deref(), Some("10.0.0.10"));
    assert!(vm_meta.jump_via_hypervisor);

    let vm_no_ip = build_vm_discovered_host(&cfg, &vm, None, &status, None);
    assert_eq!(vm_no_ip.host, "pve://pve01/qemu/104");
    assert_eq!(
        vm_no_ip.console_uri.as_deref(),
        Some("pve://pve01/qemu/104")
    );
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
fn filters_virtual_nics_and_supports_cloud_init_fallback() {
    let agent_json = serde_json::json!({
        "data": {
            "result": [
                {
                    "name": "lo",
                    "ip-addresses": [{ "ip-address-type": "ipv4", "ip-address": "127.0.0.1" }]
                },
                {
                    "name": "docker0",
                    "ip-addresses": [{ "ip-address-type": "ipv4", "ip-address": "172.17.0.1" }]
                }
            ]
        }
    });
    let live_candidates = parse_qemu_agent_interface_candidates(&agent_json);
    assert_eq!(select_best_ip(&live_candidates, None, None), None);

    // Explicit preferred_interface can still opt into a virtual interface.
    assert_eq!(
        select_best_ip(&live_candidates, None, Some("docker0")).as_deref(),
        Some("172.17.0.1")
    );

    // Otherwise fall back to cloud-init ipconfig0.
    let cfg_json = serde_json::json!({
        "data": {
            "ipconfig0": "ip=10.20.30.40/24,gw=10.20.30.1"
        }
    });
    let ci = parse_cloud_init_ipconfigs(&cfg_json);
    assert_eq!(
        select_best_ip(&ci, None, None).as_deref(),
        Some("10.20.30.40")
    );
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
    let mut cfg = sample_config();
    cfg.username = Some("root@pam".to_string());
    cfg.password = Some("super-secret-pass".to_string());
    let rendered = format!("{cfg:?}");
    assert!(!rendered.contains("super-secret-token"));
    assert!(!rendered.contains("super-secret-pass"));
    assert!(rendered.contains("[REDACTED]"));
}

#[test]
fn proxmox_config_from_source_defaults_modes_and_tls() {
    let missing_auth = Source::new(
        "home-pve".to_string(),
        SourceKind::Proxmox,
        serde_json::json!({
            "endpoint": "https://pve01.local:8006/"
        }),
    );
    assert!(ProxmoxConfig::from_source(&missing_auth).is_err());

    let fp = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let valid_token = Source::new(
        "home-pve".to_string(),
        SourceKind::Proxmox,
        serde_json::json!({
            "endpoint": "https://pve01.local:8006/",
            "fallback_endpoints": ["https://pve02.local:8006/", "https://pve01.local:8006/"],
            "auth_mode": "token",
            "token_id": "root@pam!bssh",
            "token_secret": "abc123",
            "tls_mode": "pin",
            "cert_fingerprint": fp,
            "preferred_cidr": "10.0.0.0/24",
            "preferred_interface": "eth0",
            "jump_via_hypervisor": true
        }),
    );
    let parsed = ProxmoxConfig::from_source(&valid_token).expect("valid config");
    assert_eq!(parsed.base_url(), "https://pve01.local:8006");
    assert_eq!(parsed.fallback_endpoints, vec!["https://pve02.local:8006"]);
    assert!(parsed.include_stopped, "include_stopped defaults to true");
    assert!(!parsed.insecure_tls);
    assert_eq!(parsed.tls_policy, TlsPolicy::PinFingerprint(fp.to_string()));
    assert_eq!(parsed.preferred_cidr.as_deref(), Some("10.0.0.0/24"));
    assert_eq!(parsed.preferred_interface.as_deref(), Some("eth0"));
    assert!(parsed.jump_via_hypervisor);
    assert_eq!(
        parsed.candidate_endpoints(),
        vec!["https://pve01.local:8006", "https://pve02.local:8006"]
    );

    let password_mode = Source::new(
        "home-pve".to_string(),
        SourceKind::Proxmox,
        serde_json::json!({
            "endpoint": "https://pve01.local:8006",
            "auth_mode": "password",
            "username": "root@pam",
            "password": "secret-password",
            "token_id": "ignored@pam!tok",
            "token_secret": "env:BSSH_DEFINITELY_UNSET_TOKEN_XYZ",
            "include_stopped": false
        }),
    );
    let pw_cfg = ProxmoxConfig::from_source(&password_mode).expect("password mode");
    assert!(!pw_cfg.include_stopped);
    assert!(pw_cfg.token_id.is_none());
    assert_eq!(pw_cfg.username.as_deref(), Some("root@pam"));
    assert_eq!(pw_cfg.password.as_deref(), Some("secret-password"));

    let missing_env = Source::new(
        "home-pve".to_string(),
        SourceKind::Proxmox,
        serde_json::json!({
            "endpoint": "https://pve01.local:8006",
            "token_id": "root@pam!bssh",
            "token_secret": "env:BSSH_DEFINITELY_UNSET_TOKEN_XYZ"
        }),
    );
    assert!(ProxmoxConfig::from_source(&missing_env).is_err());
}

#[test]
fn proxmox_config_from_env_and_endpoint_for_host() {
    let cfg = ProxmoxConfig::from_env_with(|key| match key {
        "PVE_ENDPOINT" => Some("https://10.0.0.10:8006/".to_string()),
        "PVE_FALLBACK_ENDPOINTS" => {
            Some("https://10.0.0.11:8006/, https://10.0.0.10:8006".to_string())
        }
        "PVE_TOKEN_ID" => Some("root@pam!cli".to_string()),
        "PVE_TOKEN_SECRET" => Some("tok-secret".to_string()),
        "PVE_INSECURE_TLS" => Some("true".to_string()),
        "PVE_JUMP_VIA_HYPERVISOR" => Some("1".to_string()),
        _ => None,
    })
    .expect("env config");

    assert_eq!(cfg.endpoint, "https://10.0.0.10:8006");
    assert_eq!(cfg.fallback_endpoints, vec!["https://10.0.0.11:8006"]);
    assert_eq!(cfg.tls_policy, TlsPolicy::Insecure);
    assert!(cfg.insecure_tls);
    assert!(cfg.jump_via_hypervisor);
    assert_eq!(cfg.endpoint_for_host("10.0.0.12"), "https://10.0.0.12:8006");
    assert_eq!(cfg.endpoint_for_host("fd00::12"), "https://[fd00::12]:8006");
}
