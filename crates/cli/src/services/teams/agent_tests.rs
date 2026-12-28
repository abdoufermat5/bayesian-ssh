use super::*;
use bssh_teams_proto::wire::Fixed;
use chrono::Utc;

fn setup() -> (AgentCredential, DeviceKeys, Uuid) {
    let admin = DeviceKeys::generate();
    let admin_dev = Uuid::new_v4();
    let agent = DeviceKeys::generate();
    let approvers = vec![Peer {
        device_id: admin_dev,
        account_id: Uuid::new_v4(),
        label: "alice@x.io".into(),
        ed25519: admin.ed25519_public(),
        x25519: admin.x25519_public(),
    }];
    let cred = AgentCredential::new(
        AgentCredentialParams {
            server_url: "https://teams.example.com".into(),
            team_id: Uuid::new_v4(),
            team_name: "ops".into(),
            agent_name: "deployer".into(),
            account_id: Uuid::new_v4(),
            device_id: Uuid::new_v4(),
            trust_root: admin.ed25519_public(),
            approvers,
            policy: "default".into(),
        },
        &agent,
    );
    (cred, admin, admin_dev)
}

fn signed(
    cred: &AgentCredential,
    admin: &DeviceKeys,
    dev: Uuid,
    v: u64,
    json: &str,
) -> SignedAgentPolicy {
    let mut p = SignedAgentPolicy {
        agent_device_id: cred.device_id,
        name: "default".into(),
        policy_json: json.into(),
        version: v,
        signed_at: Utc::now(),
        signer_device_id: dev,
        signature: Fixed::ZERO,
    };
    crypto::sign_policy(cred.team_id, &mut p, admin);
    p
}

#[test]
fn credential_is_0600_and_round_trips() {
    let (cred, _, _) = setup();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a/ops.deployer.json");
    cred.save(&path).unwrap();
    assert!(cred.save(&path).is_err(), "no overwrite");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let back = AgentCredential::load(&path).unwrap();
    assert_eq!(
        back.device_keys().unwrap().ed25519_public(),
        cred.device_keys().unwrap().ed25519_public()
    );
    assert_eq!(back.id(), "ops/deployer");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(AgentCredential::load(&path).is_err());
    }
}

#[test]
fn only_a_pinned_valid_newest_policy_is_used() {
    let (cred, admin, dev) = setup();
    let v1 = signed(&cred, &admin, dev, 1, r#"{"profile":"observe"}"#);
    let v2 = signed(&cred, &admin, dev, 2, r#"{"profile":"operate"}"#);
    let ok = verify_policy(&cred, &[v1.clone(), v2.clone()], "default", 0).unwrap();
    assert_eq!(ok.signed.version, 2);

    // Widened after signing: bad signature, falls back to the older valid one.
    let mut widened = v2.clone();
    widened.version = 3;
    widened.policy_json = r#"{"profile":"oncall"}"#.into();
    assert_eq!(
        verify_policy(&cred, &[v1.clone(), widened], "default", 0)
            .unwrap()
            .signed
            .version,
        1
    );

    // Signed by an unpinned key: refused.
    let evil = DeviceKeys::generate();
    let forged = signed(&cred, &evil, dev, 9, r#"{"profile":"oncall"}"#);
    assert!(verify_policy(&cred, &[forged], "default", 0).is_err());
    // For another agent: refused.
    let mut other = v1.clone();
    other.agent_device_id = Uuid::new_v4();
    assert!(verify_policy(&cred, &[other], "default", 0).is_err());
    // Nothing signed at all.
    assert!(verify_policy(&cred, &[], "default", 0).is_err());
    // Rollback: server replays version 1 after we saw 2.
    assert!(verify_policy(&cred, &[v1], "default", 2).is_err());
}

#[test]
fn min_version_only_goes_up() {
    let (cred, _, _) = setup();
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(load_min_version(dir.path(), &cred, "default"), 0);
    store_min_version(dir.path(), &cred, "default", 3).unwrap();
    store_min_version(dir.path(), &cred, "default", 2).unwrap();
    assert_eq!(load_min_version(dir.path(), &cred, "default"), 3);
}
