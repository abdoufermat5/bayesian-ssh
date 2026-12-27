use super::handlers::ensure_flags_allowed;
use super::*;
use crate::models::SourceKind;

fn add_request(peers: PeerScope) -> AddRequest {
    AddRequest {
        name: "src".into(),
        kind: "kind".into(),
        peers,
        ..AddRequest::default()
    }
}

#[test]
fn a_flag_of_another_kind_is_rejected_by_its_flag_name() {
    let mut request = add_request(PeerScope::Online);
    request.inventory = Some("hosts.ini".into());
    let err = ensure_flags_allowed(SourceKind::SshConfig, &request)
        .expect_err("inventory belongs to ansible");
    assert_eq!(
        err.to_string(),
        "--inventory is not valid for a ssh-config source"
    );
}

#[test]
fn tailscale_and_ssh_config_and_ansible_accept_ssh_defaults() {
    for kind in [
        SourceKind::Tailscale,
        SourceKind::SshConfig,
        SourceKind::Ansible,
    ] {
        let mut request = add_request(PeerScope::Online);
        request.user = Some("ops".into());
        request.bastion = Some("jump.example.com".into());
        request.bastion_user = Some("bastion".into());
        request.refresh_interval = Some(60);
        ensure_flags_allowed(kind, &request)
            .unwrap_or_else(|e| panic!("{kind} should accept SSH defaults: {e}"));
    }

    let mut request = add_request(PeerScope::IncludeOffline);
    request.region.push("eu-west-1".into());
    let err =
        ensure_flags_allowed(SourceKind::Tailscale, &request).expect_err("region belongs to aws");
    assert_eq!(
        err.to_string(),
        "--region is not valid for a tailscale source"
    );
}

#[test]
fn aws_and_proxmox_accept_their_provider_flags() {
    let mut aws = add_request(PeerScope::Online);
    aws.region.push("eu-west-1".into());
    aws.profile = Some("work".into());
    aws.bastion = Some("jump.example.com".into());
    aws.enable_ssm = true;
    ensure_flags_allowed(SourceKind::Aws, &aws).expect("aws flags are valid");

    let mut pve = add_request(PeerScope::Online);
    pve.endpoint = Some("https://pve.local:8006".into());
    pve.token_id = Some("root@pam!bssh".into());
    pve.token_secret = Some("secret".into());
    pve.tls_mode = Some("pin".into());
    pve.cert_fingerprint = Some("aa:bb".into());
    pve.node_filter = Some("pve-01".into());
    pve.include_stopped = true;
    pve.preferred_cidr = Some("10.0.0.0/24".into());
    pve.preferred_interface = Some("eth0".into());
    pve.jump_via_hypervisor = true;
    ensure_flags_allowed(SourceKind::Proxmox, &pve).expect("proxmox flags are valid");
}

#[test]
fn flags_are_checked_in_the_order_they_are_listed() {
    let mut request = add_request(PeerScope::Online);
    request.path = Some("~/.ssh/config".into());
    request.region.push("eu-west-1".into());
    let err = ensure_flags_allowed(SourceKind::Gcp, &request).expect_err("neither flag fits gcp");
    assert_eq!(err.to_string(), "--path is not valid for a gcp source");
}

#[test]
fn team_sources_accept_no_flags() {
    let mut request = add_request(PeerScope::Online);
    request.user = Some("root".into());
    let err = ensure_flags_allowed(SourceKind::Team, &request).expect_err("team takes nothing");
    assert_eq!(err.to_string(), "--user is not valid for a team source");
}

#[test]
fn build_source_config_maps_endpoint_compat_and_provider_keys() {
    let mut pve = add_request(PeerScope::Online);
    pve.address = Some("https://pve.local:8006".into());
    pve.insecure_tls = true;
    pve.refresh_interval = Some(90);
    let pve_cfg = handlers::build_source_config(SourceKind::Proxmox, &pve).unwrap();
    assert_eq!(pve_cfg["endpoint"], "https://pve.local:8006");
    assert_eq!(pve_cfg["insecure_tls"], true);
    assert_eq!(pve_cfg["tls_mode"], "insecure");
    assert_eq!(pve_cfg["refresh_interval_secs"], 90);

    let mut vmw = add_request(PeerScope::Online);
    vmw.endpoint = Some("https://vc.local".into());
    vmw.include_stopped = true;
    let vmw_cfg = handlers::build_source_config(SourceKind::Vmware, &vmw).unwrap();
    assert_eq!(vmw_cfg["endpoint"], "https://vc.local");
    assert_eq!(vmw_cfg["include_powered_off"], true);

    let mut k8s = add_request(PeerScope::Online);
    k8s.k8s_mode = Some("both".into());
    k8s.namespace = Some("prod".into());
    k8s.label_selector = Some("app=api".into());
    let k8s_cfg = handlers::build_source_config(SourceKind::Kubernetes, &k8s).unwrap();
    assert_eq!(k8s_cfg["mode"], "both");
    assert_eq!(k8s_cfg["namespace"], "prod");
    assert_eq!(k8s_cfg["label_selector"], "app=api");
}
