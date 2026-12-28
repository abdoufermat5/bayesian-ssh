use super::client::{esxi_to_discovered_host, extract_session_token, vm_to_discovered_host};
use super::*;
use crate::models::SourceKind;

#[test]
fn parses_vcenter_hosts_and_maps_esxi_node() {
    let json = serde_json::json!([
        {
            "host": "host-10",
            "name": "esxi-01.lab.local",
            "connection_state": "CONNECTED",
            "power_state": "POWERED_ON"
        }
    ]);
    let hosts = parse_vcenter_hosts(&json);
    assert_eq!(hosts.len(), 1);
    let discovered = esxi_to_discovered_host(hosts[0].clone(), Some("root"));
    assert_eq!(discovered.external_id, "esxi:host-10");
    assert_eq!(discovered.host, "esxi-01.lab.local");
    assert_eq!(discovered.user.as_deref(), Some("root"));
    let meta = discovered.provider_meta.expect("provider_meta");
    assert_eq!(meta.provider.as_deref(), Some("vmware"));
    assert_eq!(meta.resource_kind.as_deref(), Some("esxi"));
    assert_eq!(meta.node.as_deref(), Some("esxi-01.lab.local"));
    assert_eq!(meta.node_host.as_deref(), Some("esxi-01.lab.local"));
    assert_eq!(meta.status.as_deref(), Some("connected"));
}

#[test]
fn parses_vcenter_vms_array_and_legacy_envelope() {
    let modern = serde_json::json!([
        {
            "vm": "vm-42",
            "name": "app-01",
            "power_state": "POWERED_ON",
            "cpu_count": 4,
            "memory_size_MiB": 8192
        },
        {
            "vm": "vm-43",
            "name": "db-cold",
            "power_state": "POWERED_OFF",
            "cpu_count": 2,
            "memory_size_MiB": 4096
        }
    ]);

    let on_only = parse_vcenter_vms(&modern, false);
    assert_eq!(on_only.len(), 1);
    assert_eq!(on_only[0].vm, "vm-42");
    assert_eq!(on_only[0].cpu_count, Some(4));
    assert_eq!(on_only[0].memory_size_mib, Some(8192));

    let legacy = serde_json::json!({ "value": modern });
    let all = parse_vcenter_vms(&legacy, true);
    assert_eq!(all.len(), 2);
    assert_eq!(all[1].power_state, "POWERED_OFF");
}

#[test]
fn parses_guest_interfaces_filters_virtual_and_prefers_ipv4() {
    let json = serde_json::json!([
        {
            "name": "docker0",
            "ip": { "ip_addresses": [{ "ip_address": "172.17.0.1" }] }
        },
        {
            "name": "veth1234",
            "ip": { "ip_addresses": [{ "ip_address": "10.99.0.1" }] }
        },
        {
            "name": "ens192",
            "ip": {
                "ip_addresses": [
                    { "ip_address": "127.0.0.1" },
                    { "ip_address": "fe80::1" },
                    { "ip_address": "2001:db8::10" },
                    { "ip_address": "10.20.30.40" }
                ]
            }
        }
    ]);
    assert_eq!(
        parse_guest_interfaces(&json).as_deref(),
        Some("10.20.30.40")
    );
}

#[test]
fn parses_guest_interfaces_legacy_and_ipv6_fallback() {
    let json = serde_json::json!({
        "value": [
            {
                "ip": {
                    "ip_addresses": [
                        { "ip_address": "169.254.0.5" },
                        { "ip_address": "::1" },
                        { "ip_address": "2001:db8::77" }
                    ]
                }
            }
        ]
    });
    assert_eq!(
        parse_guest_interfaces(&json).as_deref(),
        Some("2001:db8::77")
    );
}

#[test]
fn vm_to_discovered_host_sets_console_uri_and_meta() {
    let cfg = VmwareConfig {
        endpoint: "https://vc01.local/".to_string(),
        username: "admin".to_string(),
        password: "secret".to_string(),
        insecure_tls: false,
        tls_policy: TlsPolicy::Verify,
        include_powered_off: true,
        default_user: Some("ops".to_string()),
        preferred_cidr: None,
        preferred_interface: None,
        jump_via_hypervisor: true,
    };
    let vm = VcenterVm {
        vm: "vm-7".to_string(),
        name: "rescue-box".to_string(),
        power_state: "POWERED_OFF".to_string(),
        cpu_count: Some(2),
        memory_size_mib: Some(4096),
    };
    let host = vm_to_discovered_host(vm, "vc01.local", None, &cfg);
    assert_eq!(host.host, "vsphere://vc01.local/vm-7");
    assert_eq!(
        host.console_uri.as_deref(),
        Some("vsphere://vc01.local/vm-7")
    );
    let meta = host.provider_meta.expect("provider_meta");
    assert_eq!(meta.provider.as_deref(), Some("vmware"));
    assert_eq!(meta.resource_kind.as_deref(), Some("vm"));
    assert_eq!(meta.resource_id.as_deref(), Some("vm-7"));
    assert_eq!(meta.status.as_deref(), Some("powered_off"));
    assert_eq!(meta.cpus, Some(2));
    assert_eq!(meta.memory_mb, Some(4096));
    assert!(meta.jump_via_hypervisor);
}

#[test]
fn vmware_config_defaults_include_powered_off_and_redacts_password() {
    let src = Source::new(
        "vc01".to_string(),
        SourceKind::Vmware,
        serde_json::json!({
            "endpoint": "https://vc01.local:443/",
            "username": "administrator@vsphere.local",
            "password": "very-secret-password",
            "preferred_cidr": "10.20.0.0/16",
            "preferred_interface": "ens192",
            "jump_via_hypervisor": true
        }),
    );
    let cfg = VmwareConfig::from_source(&src).expect("config");
    assert!(cfg.include_powered_off);
    assert!(cfg.jump_via_hypervisor);
    assert_eq!(cfg.preferred_cidr.as_deref(), Some("10.20.0.0/16"));
    assert_eq!(cfg.preferred_interface.as_deref(), Some("ens192"));
    let rendered = format!("{cfg:?}");
    assert!(!rendered.contains("very-secret-password"));
    assert!(rendered.contains("[REDACTED]"));
    assert_eq!(cfg.endpoint_host(), "vc01.local");
}

#[test]
fn extracts_session_token_variants() {
    assert_eq!(extract_session_token("\"abc-123\"").unwrap(), "abc-123");
    assert_eq!(
        extract_session_token(r#"{"value":"legacy-456"}"#).unwrap(),
        "legacy-456"
    );
    assert!(extract_session_token("{}").is_err());
}
