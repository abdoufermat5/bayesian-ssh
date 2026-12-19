use super::*;

#[test]
fn key_name_validation_rejects_reserved_and_traversal_names() {
    assert!(validate_key_name("id_ed25519_work").is_ok());
    assert!(validate_key_name("my-key.1").is_ok());

    for reserved in [
        "config",
        "CONFIG",
        "authorized_keys",
        "known_hosts",
        "known_hosts.old",
    ] {
        assert!(
            validate_key_name(reserved).is_err(),
            "reserved name '{reserved}' should be rejected"
        );
    }

    assert!(validate_key_name("").is_err());
    assert!(validate_key_name("../id_rsa").is_err());
    assert!(validate_key_name("sub/key").is_err());
}

#[test]
fn ssh_public_key_validation_accepts_single_line_keys_only() {
    assert!(
        validate_ssh_public_key("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMockKeyDataHere user@host")
            .is_ok()
    );
    assert!(validate_ssh_public_key("ssh-ed25519 AAAAC3==\nssh-ed25519 BBB=").is_err());
    assert!(validate_ssh_public_key("not-a-key AAAAC3==").is_err());
    assert!(validate_ssh_public_key("ssh-ed25519").is_err());
    assert!(validate_ssh_public_key("ssh-ed25519 bad$chars").is_err());
}

fn make_cert_status(
    cert_path: &str,
    key_id: &str,
    principals: &[&str],
    valid: bool,
    expired: bool,
    seconds_remaining: i64,
) -> UserCertStatus {
    UserCertStatus {
        cert_path: PathBuf::from(cert_path),
        key_id: key_id.to_string(),
        principals: principals.iter().map(|s| (*s).to_string()).collect(),
        valid_after: 1_000,
        valid_before: 5_000,
        valid,
        expired,
        seconds_remaining,
    }
}

#[test]
fn user_cert_status_dto_maps_valid_expiring_soon_and_expired_boundaries() {
    // Strictly above 1800s -> valid, not expiring soon.
    let fresh = make_cert_status(
        "/home/me/.ssh/id_ed25519-cert.pub",
        "alice@corp",
        &["deploy", "ops"],
        true,
        false,
        CERT_EXPIRING_SOON_SECS + 1,
    );
    let fresh_dto = UserCertStatusDto::from_status(&fresh);
    assert!(fresh_dto.valid);
    assert!(!fresh_dto.expired);
    assert!(!fresh_dto.expiring_soon);
    assert_eq!(fresh_dto.key_id, "alice@corp");
    assert_eq!(fresh_dto.principals, vec!["deploy", "ops"]);
    assert!(fresh_dto.summary.contains("cert valid"));

    // Exact boundary 1800s -> valid AND expiring_soon.
    let boundary = make_cert_status(
        "/home/me/.ssh/id_ed25519-cert.pub",
        "alice@corp",
        &["deploy"],
        true,
        false,
        CERT_EXPIRING_SOON_SECS,
    );
    let boundary_dto = UserCertStatusDto::from_status(&boundary);
    assert!(boundary_dto.valid);
    assert!(!boundary_dto.expired);
    assert!(boundary_dto.expiring_soon);

    // Expired -> expired=true, valid=false, expiring_soon=false.
    let expired = make_cert_status(
        "/home/me/.ssh/id_old-cert.pub",
        "bob@corp",
        &["admin"],
        false,
        true,
        -420,
    );
    let expired_dto = UserCertStatusDto::from_status(&expired);
    assert!(!expired_dto.valid);
    assert!(expired_dto.expired);
    assert!(!expired_dto.expiring_soon);
    assert_eq!(expired_dto.seconds_remaining, -420);
    assert!(expired_dto.summary.contains("cert EXPIRED"));

    // Not yet valid -> valid=false, expired=false, expiring_soon=false.
    let future = make_cert_status(
        "/home/me/.ssh/id_future-cert.pub",
        "future@corp",
        &[],
        false,
        false,
        3_600,
    );
    let future_dto = UserCertStatusDto::from_status(&future);
    assert!(!future_dto.valid);
    assert!(!future_dto.expired);
    assert!(!future_dto.expiring_soon);
    assert!(future_dto.summary.contains("not yet valid"));
}

#[test]
fn corrupt_companion_cert_degrades_cleanly_to_none() {
    let dir = tempfile::tempdir().unwrap();
    let pub_path = dir.path().join("id_ed25519.pub");
    let cert_path = dir.path().join("id_ed25519-cert.pub");
    fs::write(
        &pub_path,
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMockKey test@host\n",
    )
    .unwrap();
    fs::write(&cert_path, "not-a-valid-openssh-certificate!!!\n").unwrap();

    let key = security::SshKeyInfo {
        name: "id_ed25519".into(),
        key_type: "ssh-ed25519".into(),
        fingerprint: "SHA256:mock".into(),
        comment: "test@host".into(),
        public_key: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMockKey test@host".into(),
        public_key_path: pub_path.display().to_string(),
        private_key_path: None,
        private_key_permission: "PUBLIC_ONLY".into(),
        is_secure: true,
    };
    let enriched = enrich_ssh_key(key);
    assert!(enriched.cert_status.is_none());
}

#[test]
fn collect_env_cert_expiry_notices_filters_deduplicates_and_orders() {
    let mut prod_a = Connection::new("prod-a".into(), "10.0.0.1".into(), "deploy".into(), 22);
    prod_a.key_path = Some("/keys/id_expiring".into());
    let mut prod_b = Connection::new("prod-b".into(), "10.0.0.2".into(), "deploy".into(), 22);
    prod_b.key_path = Some("/keys/id_expiring".into());
    let mut legacy = Connection::new("legacy".into(), "10.0.0.3".into(), "root".into(), 22);
    legacy.key_path = Some("/keys/id_expired".into());
    let mut healthy = Connection::new("healthy".into(), "10.0.0.4".into(), "ops".into(), 22);
    healthy.key_path = Some("/keys/id_fresh".into());
    let mut corrupt = Connection::new("corrupt".into(), "10.0.0.5".into(), "ops".into(), 22);
    corrupt.key_path = Some("/keys/id_corrupt".into());
    let no_key = Connection::new("no-key".into(), "10.0.0.6".into(), "ops".into(), 22);

    let notices = collect_env_cert_expiry_notices(
        &[prod_b, prod_a, legacy, healthy, corrupt, no_key],
        |path| match path.to_string_lossy().as_ref() {
            "/keys/id_expiring" => Some(make_cert_status(
                "/keys/id_expiring-cert.pub",
                "deploy@corp",
                &["deploy"],
                true,
                false,
                900,
            )),
            "/keys/id_expired" => Some(make_cert_status(
                "/keys/id_expired-cert.pub",
                "root@corp",
                &["root"],
                false,
                true,
                -120,
            )),
            "/keys/id_fresh" => Some(make_cert_status(
                "/keys/id_fresh-cert.pub",
                "ops@corp",
                &["ops"],
                true,
                false,
                7_200,
            )),
            _ => None,
        },
    );

    assert_eq!(notices.len(), 2);
    // Expired comes first.
    assert_eq!(notices[0].key_id, "root@corp");
    assert!(notices[0].expired);
    assert!(!notices[0].expiring_soon);
    assert_eq!(notices[0].connection_names, vec!["legacy"]);

    // Expiring soon comes second, deduplicated with sorted connection names.
    assert_eq!(notices[1].key_id, "deploy@corp");
    assert!(!notices[1].expired);
    assert!(notices[1].expiring_soon);
    assert_eq!(notices[1].connection_names, vec!["prod-a", "prod-b"]);
}
