use super::*;

#[test]
fn local_three_part_defaults_loopback() {
    let (bh, bp, rh, rp) = parse_local_spec("8080:db.internal:5432").unwrap();
    assert_eq!(bh, "127.0.0.1");
    assert_eq!(bp, 8080);
    assert_eq!(rh, "db.internal");
    assert_eq!(rp, 5432);
}

#[test]
fn local_four_part_custom_bind() {
    let (bh, bp, rh, rp) = parse_local_spec("0.0.0.0:3306:mysql.lan:3306").unwrap();
    assert_eq!(bh, "0.0.0.0");
    assert_eq!(bp, 3306);
    assert_eq!(rh, "mysql.lan");
    assert_eq!(rp, 3306);
}

#[test]
fn local_invalid_spec_errors() {
    assert!(parse_local_spec("8080").is_err());
    assert!(parse_local_spec("bad:port:host:80").is_err());
    assert!(parse_local_spec("8080::80").is_err());
    assert!(parse_local_spec(":8080:host:80").is_err());
    assert!(parse_local_spec("0:host:80").is_err());
    assert!(parse_local_spec("8080:host:0").is_err());
    assert!(parse_local_spec("a:1:host:2:3").is_err());
    assert!(parse_local_spec("[::1:8080:host:80").is_err());
    assert!(parse_local_spec("::1]:8080:host:80").is_err());
}

#[test]
fn local_bracketed_ipv6() {
    let (bh, bp, rh, rp) = parse_local_spec("[::1]:8080:[fe80::1]:80").unwrap();
    assert_eq!(bh, "::1");
    assert_eq!(bp, 8080);
    assert_eq!(rh, "fe80::1");
    assert_eq!(rp, 80);

    let (bh, bp, rh, rp) = parse_local_spec("5432:[::1]:5432").unwrap();
    assert_eq!(bh, "127.0.0.1");
    assert_eq!(bp, 5432);
    assert_eq!(rh, "::1");
    assert_eq!(rp, 5432);
}

#[test]
fn remote_spec_parsing() {
    let (rb, rp, lh, lp) = parse_remote_spec("8080:127.0.0.1:3000").unwrap();
    assert_eq!(rb, "127.0.0.1");
    assert_eq!(rp, 8080);
    assert_eq!(lh, "127.0.0.1");
    assert_eq!(lp, 3000);

    let (rb, rp, lh, lp) = parse_remote_spec("0.0.0.0:9000:localhost:4000").unwrap();
    assert_eq!(rb, "0.0.0.0");
    assert_eq!(rp, 9000);
    assert_eq!(lh, "localhost");
    assert_eq!(lp, 4000);

    let (rb, rp, lh, lp) = parse_remote_spec("[::]:8443:[::1]:443").unwrap();
    assert_eq!(rb, "::");
    assert_eq!(rp, 8443);
    assert_eq!(lh, "::1");
    assert_eq!(lp, 443);

    assert!(parse_remote_spec("8080").is_err());
    assert!(parse_remote_spec("0:127.0.0.1:3000").is_err());
    assert!(parse_remote_spec("8080::3000").is_err());
}

#[test]
fn dynamic_spec_parsing() {
    let (bh, bp) = parse_dynamic_spec("1080").unwrap();
    assert_eq!(bh, "127.0.0.1");
    assert_eq!(bp, 1080);

    let (bh, bp) = parse_dynamic_spec("0.0.0.0:1080").unwrap();
    assert_eq!(bh, "0.0.0.0");
    assert_eq!(bp, 1080);

    let (bh, bp) = parse_dynamic_spec("[::1]:9050").unwrap();
    assert_eq!(bh, "::1");
    assert_eq!(bp, 9050);

    let (bh, bp) = parse_dynamic_spec("[::]:9050").unwrap();
    assert_eq!(bh, "::");
    assert_eq!(bp, 9050);

    assert!(parse_dynamic_spec("").is_err());
    assert!(parse_dynamic_spec("0").is_err());
    assert!(parse_dynamic_spec(":1080").is_err());
    assert!(parse_dynamic_spec("127.0.0.1:1080:2080").is_err());
    assert!(parse_dynamic_spec("[::1:1080").is_err());
    assert!(parse_dynamic_spec("127.0.0.1:notaport").is_err());
}

#[test]
fn non_loopback_and_exposure_warnings() {
    assert!(!is_non_loopback_host("127.0.0.1"));
    assert!(!is_non_loopback_host("::1"));
    assert!(!is_non_loopback_host("[::1]"));
    assert!(!is_non_loopback_host("localhost"));
    assert!(is_non_loopback_host("0.0.0.0"));
    assert!(is_non_loopback_host("::"));
    assert!(is_non_loopback_host("[::]"));
    assert!(is_non_loopback_host("*"));
    assert!(is_non_loopback_host("192.168.1.5"));

    // Loopback -L and -D emit no warning.
    assert!(
        exposure_warning(
            TunnelKind::Local,
            "127.0.0.1",
            5432,
            Some(("localhost", 5432)),
            "db01"
        )
        .is_none()
    );
    assert!(
        exposure_warning(TunnelKind::Local, "::1", 5432, Some(("::1", 5432)), "db01").is_none()
    );
    assert!(exposure_warning(TunnelKind::Dynamic, "localhost", 1080, None, "bastion").is_none());

    // Non-loopback -L and -D emit warnings.
    let local_warn = exposure_warning(
        TunnelKind::Local,
        "0.0.0.0",
        5432,
        Some(("db.internal", 5432)),
        "db01",
    )
    .expect("non-loopback -L should warn");
    assert!(local_warn.contains("non-loopback"));
    assert!(local_warn.contains("0.0.0.0:5432"));

    let dyn_warn = exposure_warning(TunnelKind::Dynamic, "::", 1080, None, "bastion")
        .expect("non-loopback -D should warn");
    assert!(dyn_warn.contains("[::]:1080"));

    // -R ALWAYS warns, even on loopback, and flags GatewayPorts when non-loopback.
    let remote_loopback = exposure_warning(
        TunnelKind::Remote,
        "127.0.0.1",
        8080,
        Some(("127.0.0.1", 3000)),
        "app01",
    )
    .expect("loopback -R should warn");
    assert!(remote_loopback.contains("-R"));
    assert!(remote_loopback.contains("app01"));

    let remote_exposed = exposure_warning(
        TunnelKind::Remote,
        "0.0.0.0",
        8080,
        Some(("127.0.0.1", 3000)),
        "app01",
    )
    .expect("non-loopback -R should warn");
    assert!(remote_exposed.contains("non-loopback"));
    assert!(remote_exposed.contains("GatewayPorts"));
}

#[test]
fn remote_forward_argv_direct_and_options() {
    let mut conn = Connection::new("app01".into(), "10.0.1.5".into(), "deploy".into(), 2222);
    conn.use_kerberos = true;
    conn.key_path = Some("/home/user/.ssh/id_ed25519".into());

    let argv = build_remote_forward_argv(&conn, "::1", 8080, "::1", 3000, "strict", false);
    assert_eq!(argv[0], "ssh");
    assert!(argv.contains(&"-K".to_string()));
    assert!(
        argv.windows(2)
            .any(|w| w == ["-i", "/home/user/.ssh/id_ed25519"])
    );
    assert!(
        argv.windows(2)
            .any(|w| w == ["-o", "StrictHostKeyChecking=yes"])
    );
    assert!(
        argv.windows(2)
            .any(|w| w == ["-o", "ExitOnForwardFailure=yes"])
    );
    assert!(argv.windows(2).any(|w| w == ["-p", "2222"]));
    assert!(
        argv.windows(2)
            .any(|w| w == ["-R", "[::1]:8080:[::1]:3000"])
    );
    assert!(argv.contains(&"-N".to_string()));
    assert_eq!(&argv[argv.len() - 2..], &["--", "deploy@10.0.1.5"]);
}

#[test]
fn remote_forward_argv_supports_jump_and_cloud_bastion() {
    let mut jump_conn = Connection::new("app01".into(), "10.0.1.5".into(), "deploy".into(), 22);
    jump_conn.bastion = Some("jump.example.com".into());
    jump_conn.bastion_user = Some("ops".into());

    let argv = build_remote_forward_argv(
        &jump_conn,
        "127.0.0.1",
        8080,
        "127.0.0.1",
        3000,
        "accept-new",
        false,
    );
    assert!(argv.windows(2).any(|w| w == ["-J", "ops@jump.example.com"]));
    assert!(
        argv.windows(2)
            .any(|w| w == ["-o", "StrictHostKeyChecking=accept-new"])
    );

    let mut ssm_conn = Connection::new(
        "ec2".into(),
        "i-0123456789abcdef0".into(),
        "ec2-user".into(),
        22,
    );
    ssm_conn.bastion = Some("ssm://eu-west-1".into());
    let argv = build_remote_forward_argv(
        &ssm_conn,
        "127.0.0.1",
        8080,
        "127.0.0.1",
        3000,
        "strict",
        false,
    );
    assert!(!argv.contains(&"-J".to_string()));
    assert!(
        argv.iter()
            .any(|a| a.starts_with("ProxyCommand=") && a.contains("aws ssm"))
    );
}
