use super::*;
use crate::services::transport::vmware_console::VmwareConsoleMode;

#[test]
fn routes_proxmox_and_vmware_uris() {
    let pve = parse_console_route("pve://pve-01/qemu/104?serial=serial0").unwrap();
    assert!(matches!(
        pve,
        ConsoleRoute::Proxmox(t) if t.node == "pve-01" && t.vmid == Some(104)
    ));

    let vs = parse_console_route("vsphere://vc01.local/vm-42?mode=serial").unwrap();
    assert!(matches!(
        vs,
        ConsoleRoute::Vmware(t) if t.host == "vc01.local" && t.vm_id == "vm-42"
    ));

    let mks = parse_console_route("vsphere://vc01.local/vm-99?mode=webmks").unwrap();
    assert!(matches!(
        mks,
        ConsoleRoute::Vmware(t) if t.mode == VmwareConsoleMode::WebMks
    ));
}

#[test]
fn routes_docker_local_and_remote_uris() {
    let local = parse_console_route("docker://nginx?shell=/bin/bash").unwrap();
    assert!(matches!(
        local,
        ConsoleRoute::DockerLocal(t) if t.container == "nginx" && t.effective_shell() == "/bin/bash"
    ));

    let remote = parse_console_route("docker://host1.local/api?user=app").unwrap();
    assert_eq!(
        remote,
        ConsoleRoute::DockerRemote {
            ssh_host: "host1.local".into(),
            container: "api".into(),
            shell: None,
            user: Some("app".into()),
        }
    );
}

#[test]
fn routes_k8s_and_ssm_uris() {
    let k8s = parse_console_route("k8s://prod/web-0").unwrap();
    assert!(matches!(
        k8s,
        ConsoleRoute::Kubernetes(t) if t.namespace == "prod" && t.pod == "web-0"
    ));

    let ssm_path = parse_console_route("ssm://eu-west-1/i-0123456789abcdef0").unwrap();
    assert_eq!(
        ssm_path,
        ConsoleRoute::AwsSsm {
            region: Some("eu-west-1".into()),
            instance_id: "i-0123456789abcdef0".into(),
        }
    );

    let ssm_query = parse_console_route("ssm://i-0123456789abcdef0?region=us-east-1").unwrap();
    assert_eq!(
        ssm_query,
        ConsoleRoute::AwsSsm {
            region: Some("us-east-1".into()),
            instance_id: "i-0123456789abcdef0".into(),
        }
    );

    let ssm_no_region = parse_console_route("ssm://i-0123456789abcdef0").unwrap();
    assert_eq!(
        ssm_no_region,
        ConsoleRoute::AwsSsm {
            region: None,
            instance_id: "i-0123456789abcdef0".into(),
        }
    );
}

#[test]
fn rejects_unsupported_console_uri_schemes() {
    assert!(parse_console_route("ssh://example.com").is_err());
    assert!(parse_console_route("10.0.0.5").is_err());
    assert!(parse_console_route("ssm://").is_err());
    assert!(parse_console_route("ssm://a/b/c").is_err());
}
