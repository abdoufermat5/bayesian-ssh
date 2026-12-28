use super::*;

#[test]
fn rejects_option_like_user_and_host() {
    assert!(validate_user_field("-oProxyCommand=reboot", "User").is_err());
    assert!(validate_host_field("-oProxyCommand", "Host", true).is_err());
    assert!(validate_user_field("deploy", "User").is_ok());
    assert!(validate_host_field("db-1.example.com", "Host", true).is_ok());
}

#[test]
fn bracketed_ipv6_content_is_checked() {
    assert!(validate_host_field("[::1]", "Host", true).is_ok());
    assert!(validate_host_field("[fe80::1%eth0]", "Host", true).is_ok());
    assert!(validate_host_field("[]", "Host", true).is_err());
    assert!(validate_host_field("[::1;touch /tmp/x]", "Host", true).is_err());
    assert!(validate_host_field("[::1", "Host", true).is_err());
}

#[test]
fn validates_cloud_transport_bastion_uris() {
    assert!(
        validate_connection_fields(
            "ssm-box",
            "i-0123456789abcdef0",
            "ec2-user",
            Some("ssm://eu-west-1?profile=prod"),
            None,
            None,
        )
        .is_ok()
    );
    assert!(
        validate_connection_fields(
            "ssm-default",
            "i-0123456789abcdef0",
            "ec2-user",
            Some("ssm://"),
            None,
            None,
        )
        .is_ok()
    );
    assert!(
        validate_connection_fields(
            "iap-box",
            "web-1",
            "ubuntu",
            Some("iap://my-proj/europe-west1-b"),
            None,
            None,
        )
        .is_ok()
    );
    assert!(
        validate_connection_fields(
            "cf-box",
            "ssh.example.com",
            "deploy",
            Some("cloudflared://"),
            None,
            None,
        )
        .is_ok()
    );
    assert!(
        validate_connection_fields(
            "az-box",
            "/subscriptions/sub-1/resourceGroups/rg-prod/providers/Microsoft.Compute/virtualMachines/vm-1",
            "azureuser",
            Some("az-bastion://rg-prod/bastion-eu"),
            None,
            None,
        )
        .is_ok()
    );
    // Reject shell injection inside cloud URIs.
    assert!(
        validate_connection_fields(
            "bad-ssm",
            "i-123",
            "ec2-user",
            Some("ssm://eu-west-1?profile=prod;id"),
            None,
            None,
        )
        .is_err()
    );
    assert!(
        validate_connection_fields(
            "bad-cf",
            "ssh.example.com",
            "deploy",
            Some("cloudflared://evil"),
            None,
            None,
        )
        .is_err()
    );
}

#[test]
fn validates_console_uris_and_rejects_injection_and_traversal() {
    for valid in [
        "pve://cluster1/pve-node-1/qemu/104",
        "vsphere://vcenter.local/vm/vm-42",
        "docker://host1/container-abc",
        "k8s://prod/api-pod-0?container=app",
        "ssm://i-0123456789abcdef0?region=eu-west-1",
    ] {
        assert!(is_console_uri(valid), "expected console URI: {valid}");
        assert!(
            validate_console_uri(valid, "Console URI").is_ok(),
            "expected valid console URI: {valid}"
        );
        assert!(
            validate_connection_fields("vm", valid, "root", None, None, None).is_ok(),
            "expected valid host console URI: {valid}"
        );
    }

    assert!(!is_console_uri("10.0.0.5"));
    assert!(!is_console_uri("ssh://example.com"));

    for invalid in [
        "",
        "pve://",
        "ssh://host/path",
        "pve://node/qemu/104;id",
        "pve://node/qemu/104$(whoami)",
        "docker://host/`id`",
        "k8s://ns/pod with space",
        "vsphere://vcenter/vm/'evil'",
        "pve://node/../../etc/passwd",
        "k8s://ns/pod?container=..",
        "pve://node\\evil",
        "pve://node/qemu/104|cat",
        "pve://node/qemu/104&bg",
        "pve://node/qemu/104#frag",
        "pve://node/qemu/104!bang",
        "pve://node/qemu/104*glob",
    ] {
        assert!(
            validate_console_uri(invalid, "Console URI").is_err(),
            "expected rejected console URI: {invalid:?}"
        );
    }

    let too_long = format!("pve://{}", "a".repeat(510));
    assert!(validate_console_uri(&too_long, "Console URI").is_err());

    let mut conn = super::super::Connection::new("vm".into(), "10.0.0.5".into(), "root".into(), 22);
    conn.console_uri = Some("pve://node/qemu/104;id".into());
    assert!(conn.validate().is_err());
    conn.console_uri = Some("pve://node/qemu/104".into());
    assert!(conn.validate().is_ok());
}
