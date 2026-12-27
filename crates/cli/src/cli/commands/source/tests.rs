use super::handlers::ensure_flags_allowed;
use super::*;
use crate::models::SourceKind;

fn add_request(peers: PeerScope) -> AddRequest {
    AddRequest {
        name: "src".into(),
        kind: "kind".into(),
        path: None,
        inventory: None,
        profile: None,
        region: Vec::new(),
        address: None,
        project: None,
        user: None,
        bastion: None,
        bastion_user: None,
        peers,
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
fn tailscale_accepts_only_include_offline() {
    let mut request = add_request(PeerScope::IncludeOffline);
    request.region.push("eu-west-1".into());
    let err =
        ensure_flags_allowed(SourceKind::Tailscale, &request).expect_err("region belongs to aws");
    assert_eq!(
        err.to_string(),
        "--region is not valid for a tailscale source"
    );
    assert!(
        ensure_flags_allowed(
            SourceKind::Tailscale,
            &add_request(PeerScope::IncludeOffline)
        )
        .is_ok()
    );
}

#[test]
fn aws_accepts_its_own_flags() {
    let mut request = add_request(PeerScope::Online);
    request.region.push("eu-west-1".into());
    request.profile = Some("work".into());
    request.bastion = Some("jump.example.com".into());
    ensure_flags_allowed(SourceKind::Aws, &request).expect("aws flags are valid");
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
