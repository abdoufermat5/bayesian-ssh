use super::{is_private_key_candidate, is_uri_only_target};
use std::path::Path;

#[test]
fn public_ssh_files_are_not_key_candidates() {
    for name in [
        "id_ed25519.pub",
        "known_hosts",
        "known_hosts.old",
        "config",
        "authorized_keys",
    ] {
        assert!(!is_private_key_candidate(Path::new(name)), "{name}");
    }
    for name in ["id_ed25519", "id_rsa", "work_key", "deploy.pem"] {
        assert!(is_private_key_candidate(Path::new(name)), "{name}");
    }
}

#[test]
fn uri_only_targets_are_skipped_by_pqc_audit() {
    for target in [
        "pve://node01/lxc/104",
        "vsphere://vcenter/vm-12",
        "k8s://prod/default/pod-0",
        "docker://app",
        "ssm://i-0123456789abcdef0",
        "iap://proj/zone/vm",
    ] {
        assert!(is_uri_only_target(target), "{target}");
    }
    for host in ["web-prod.example.com", "10.0.1.5", "::1", "ssh://web01"] {
        assert!(!is_uri_only_target(host), "{host}");
    }
}
