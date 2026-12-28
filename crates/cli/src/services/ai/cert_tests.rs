use super::*;

fn config_in(dir: &Path) -> AppConfig {
    AppConfig {
        database_path: dir.join("env").join("bssh.db"),
        ..AppConfig::default()
    }
}

fn test_ca() -> PrivateKey {
    ephemeral_ed25519().expect("ca key")
}

#[test]
fn issue_and_verify_round_trip() {
    let ca = test_ca();
    let now = SystemTime::now();
    let ttl = Duration::from_secs(120);
    let issued = issue_with_ca(
        &ca,
        "ls -l /var/log",
        ttl,
        Some("10.0.0.0/8,2001:db8::1"),
        now,
    )
    .expect("issue");
    verify_issued(
        &issued,
        ca.public_key(),
        "ls -l /var/log",
        Some("10.0.0.0/8,2001:db8::1"),
        ttl,
        now,
    )
    .expect("verify");

    let cert = Certificate::from_openssh(&issued.certificate_openssh).expect("parse");
    assert_eq!(cert.valid_principals(), [AGENT_PRINCIPAL.to_string()]);
    assert!(cert.key_id().starts_with("bssh:ai:"));
    assert_eq!(cert.valid_after(), unix_secs(now).unwrap() - 300);
    assert_eq!(cert.valid_before(), unix_secs(now).unwrap() + 120);
    assert!(cert.extensions().is_empty());
    assert_eq!(cert.critical_options().len(), 2);
}

#[test]
fn force_command_is_stored_verbatim() {
    let ca = test_ca();
    let cmd = "sh -c 'echo \"a b\" && true'; $(x) `y`\nnext";
    let issued =
        issue_with_ca(&ca, cmd, Duration::from_secs(60), None, SystemTime::now()).expect("issue");
    let cert = Certificate::from_openssh(&issued.certificate_openssh).expect("parse");
    assert_eq!(
        cert.critical_options()
            .get("force-command")
            .map(String::as_str),
        Some(cmd)
    );
    assert!(cert.critical_options().get("source-address").is_none());
}

#[test]
fn every_certificate_is_unique() {
    let ca = test_ca();
    let a = issue_with_ca(&ca, "id", Duration::from_secs(60), None, SystemTime::now()).unwrap();
    let b = issue_with_ca(&ca, "id", Duration::from_secs(60), None, SystemTime::now()).unwrap();
    assert_ne!(a.key_id, b.key_id);
    assert_ne!(a.certificate_openssh, b.certificate_openssh);
    assert_ne!(*a.private_key_openssh, *b.private_key_openssh);
}

#[test]
fn wrong_ca_and_expiry_are_rejected() {
    let ca = test_ca();
    let other = test_ca();
    let now = SystemTime::now();
    let ttl = Duration::from_secs(120);
    let issued = issue_with_ca(&ca, "id", ttl, None, now).unwrap();
    assert!(verify_issued(&issued, other.public_key(), "id", None, ttl, now).is_err());
    let later = now + Duration::from_secs(121);
    assert!(verify_issued(&issued, ca.public_key(), "id", None, ttl, later).is_err());
    assert!(verify_issued(&issued, ca.public_key(), "other", None, ttl, now).is_err());
    assert!(verify_issued(&issued, ca.public_key(), "id", Some("10.0.0.1"), ttl, now).is_err());
}

#[test]
fn bad_requests_are_refused() {
    let ca = test_ca();
    let now = SystemTime::now();
    let ok = Duration::from_secs(60);
    assert!(issue_with_ca(&ca, "", ok, None, now).is_err());
    assert!(issue_with_ca(&ca, "a\0b", ok, None, now).is_err());
    assert!(issue_with_ca(&ca, "id", Duration::ZERO, None, now).is_err());
    assert!(issue_with_ca(&ca, "id", MAX_CERT_TTL + Duration::from_secs(1), None, now).is_err());
    assert!(issue_with_ca(&ca, "id", MAX_CERT_TTL, None, now).is_ok());
    for bad in [
        "",
        "not-an-ip",
        "10.0.0.1/33",
        "::1/129",
        "10.0.0.1,",
        "10.0.0.1/x",
        "1.2.3.4;x",
    ] {
        assert!(
            issue_with_ca(&ca, "id", ok, Some(bad), now).is_err(),
            "{bad:?} should be refused"
        );
    }
}

#[test]
fn init_ca_plain_then_issue() {
    let tmp = tempfile::tempdir().unwrap();
    let config = config_in(tmp.path());
    assert!(!ca_available(&config));
    assert!(ca_public_key(&config).is_err());

    let pub_line = init_ca(&config, None).expect("init");
    assert!(ca_available(&config));
    assert!(!ca_sealed(&config));
    assert_eq!(ca_public_key(&config).unwrap(), pub_line);
    assert!(ca_fingerprint(&config).unwrap().starts_with("SHA256:"));
    assert!(init_ca(&config, None).is_err(), "no silent overwrite");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: PathBuf| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(ca_dir(&config)), 0o700);
        assert_eq!(mode(plain_path(&config)), 0o600);
    }

    let ttl = Duration::from_secs(120);
    let issued = issue(&config, "uptime", ttl, None).expect("issue");
    let ca = PublicKey::from_openssh(&pub_line).unwrap();
    verify_issued(&issued, &ca, "uptime", None, ttl, SystemTime::now()).expect("verify");
}

#[cfg(unix)]
#[test]
fn issue_refuses_a_world_readable_ca_key() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let config = config_in(tmp.path());
    init_ca(&config, None).unwrap();
    let key = plain_path(&config);
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644)).unwrap();
    let err = issue(&config, "id", Duration::from_secs(60), None).unwrap_err();
    assert!(err.to_string().contains("readable by others"), "{err}");
}

#[test]
fn sealed_ca_needs_its_passphrase() {
    let tmp = tempfile::tempdir().unwrap();
    let config = config_in(tmp.path());
    let pub_line = init_ca(&config, Some("correct horse battery")).expect("init");
    assert!(ca_sealed(&config));
    assert!(
        !plain_path(&config).exists(),
        "no plaintext copy next to the sealed key"
    );
    let sealed = std::fs::read(sealed_path(&config)).unwrap();
    assert!(!String::from_utf8_lossy(&sealed).contains("OPENSSH PRIVATE KEY"));

    // The passphrase comes from the environment in `load_ca`; pass it directly
    // here so the test never mutates the process environment.
    let err = load_ca_with(&config, None).unwrap_err();
    assert!(err.to_string().contains(CA_PASSPHRASE_ENV), "{err}");
    assert!(load_ca_with(&config, Some(String::new())).is_err());
    assert!(load_ca_with(&config, Some("wrong passphrase".into())).is_err());

    let ca_key = load_ca_with(&config, Some("correct horse battery".into()))
        .expect("open the CA with the right passphrase");
    let issued = issue_with_ca(
        &ca_key,
        "id",
        Duration::from_secs(60),
        None,
        SystemTime::now(),
    )
    .expect("issue with the right passphrase");
    let ca = PublicKey::from_openssh(&pub_line).unwrap();
    verify_issued(
        &issued,
        &ca,
        "id",
        None,
        Duration::from_secs(60),
        SystemTime::now(),
    )
    .expect("verify");
}

#[test]
fn key_body_extracts_base64() {
    assert_eq!(key_body("ssh-ed25519 AAAAC3 comment"), Some("AAAAC3"));
    assert_eq!(key_body("ssh-ed25519"), None);
}

mod wire_tests {
    use super::super::*;
    use russh::keys::PublicKeyOrCertificate;
    use russh::keys::ssh_key::private::Ed25519Keypair;
    use russh::server::{self, Auth, Msg, Server as _, Session};
    use russh::{Channel, ChannelId, client};
    use std::sync::Arc;
    use tokio::net::TcpListener;

    fn key(seed: u8) -> PrivateKey {
        PrivateKey::from(Ed25519Keypair::from_seed(&[seed; 32]))
    }

    #[derive(Clone)]
    struct TestServer {
        ca: PublicKey,
    }

    struct TestHandler {
        ca: PublicKey,
        force_command: Option<String>,
        source_address: Option<String>,
    }

    impl server::Server for TestServer {
        type Handler = TestHandler;
        fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> TestHandler {
            TestHandler {
                ca: self.ca.clone(),
                force_command: None,
                source_address: None,
            }
        }
    }

    impl server::Handler for TestHandler {
        type Error = russh::Error;

        async fn auth_openssh_certificate(
            &mut self,
            user: &str,
            cert: &Certificate,
        ) -> Result<Auth, Self::Error> {
            let now = unix_secs(SystemTime::now()).unwrap_or(0);
            // AuthorizedPrincipalsFile for `bssh-agent`: principal bssh-agent, account bssh-agent.
            let ok = cert
                .validate_at(now, [&self.ca.fingerprint(HashAlg::Sha256)])
                .is_ok()
                && user == AGENT_PRINCIPAL
                && cert.valid_principals().iter().any(|p| p == AGENT_PRINCIPAL);
            if ok {
                self.force_command = cert.critical_options().get("force-command").cloned();
                self.source_address = cert.critical_options().get("source-address").cloned();
                Ok(Auth::Accept)
            } else {
                Ok(Auth::reject())
            }
        }

        async fn channel_open_session(
            &mut self,
            _channel: Channel<Msg>,
            reply: server::ChannelOpenHandle,
            _session: &mut Session,
        ) -> Result<(), Self::Error> {
            reply.accept().await;
            Ok(())
        }

        async fn pty_request(
            &mut self,
            channel: ChannelId,
            _: &str,
            _: u32,
            _: u32,
            _: u32,
            _: u32,
            _: &[(russh::Pty, u32)],
            session: &mut Session,
        ) -> Result<(), Self::Error> {
            // No `permit-pty` extension on our certificates: sshd refuses the request.
            session.channel_failure(channel)?;
            Ok(())
        }

        async fn exec_request(
            &mut self,
            channel: ChannelId,
            data: &[u8],
            session: &mut Session,
        ) -> Result<(), Self::Error> {
            let ran = self
                .force_command
                .clone()
                .unwrap_or_else(|| String::from_utf8_lossy(data).into_owned());
            session.channel_success(channel)?;
            let src = self.source_address.clone().unwrap_or_default();
            session.data(channel, format!("ran: {ran}|src: {src}").into_bytes())?;
            session.exit_status_request(channel, 0)?;
            session.eof(channel)?;
            session.close(channel)?;
            Ok(())
        }
    }

    struct AcceptAll;
    impl client::Handler for AcceptAll {
        type Error = russh::Error;
        async fn check_server_key(
            &mut self,
            _: &PublicKeyOrCertificate,
        ) -> Result<bool, Self::Error> {
            Ok(true)
        }
    }

    async fn start(ca: &PrivateKey) -> std::net::SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let config = Arc::new(server::Config {
            keys: vec![key(99)],
            auth_rejection_time: Duration::from_millis(1),
            auth_rejection_time_initial: Some(Duration::from_millis(1)),
            ..Default::default()
        });
        let mut srv = TestServer {
            ca: ca.public_key().clone(),
        };
        tokio::spawn(async move {
            let _ = srv.run_on_socket(config, &listener).await;
        });
        addr
    }

    /// Log in with `issued` as `user`. `(accepted, output, pty_granted)`.
    async fn login(
        addr: std::net::SocketAddr,
        user: &str,
        issued: &IssuedCert,
    ) -> Result<(bool, String, bool)> {
        let key = PrivateKey::from_openssh(issued.private_key_openssh.as_bytes())
            .map_err(|e| anyhow!("{e}"))?;
        let cert =
            Certificate::from_openssh(&issued.certificate_openssh).map_err(|e| anyhow!("{e}"))?;
        let mut handle =
            client::connect(Arc::new(client::Config::default()), addr, AcceptAll).await?;
        let ok = handle
            .authenticate_openssh_cert(user, Arc::new(key), cert)
            .await?
            .success();
        let (mut out, mut pty) = (String::new(), false);
        if ok {
            let mut ch = handle.channel_open_session().await?;
            pty = ch
                .request_pty(true, "xterm", 80, 24, 0, 0, &[])
                .await
                .is_ok()
                && matches!(ch.wait().await, Some(russh::ChannelMsg::Success));
            ch.exec(true, "the client's own command".as_bytes()).await?;
            while let Some(msg) = ch.wait().await {
                if let russh::ChannelMsg::Data { data } = msg {
                    out.push_str(&String::from_utf8_lossy(&data));
                }
            }
        }
        Ok((ok, out, pty))
    }

    #[tokio::test]
    async fn issued_certificate_logs_in_and_the_forced_command_wins() {
        let ca = key(1);
        let addr = start(&ca).await;
        let issued = issue_with_ca(
            &ca,
            "journalctl -n 5",
            Duration::from_secs(60),
            Some("127.0.0.1"),
            SystemTime::now(),
        )
        .expect("issue");
        let (ok, out, pty) = login(addr, AGENT_PRINCIPAL, &issued).await.expect("login");
        assert!(ok, "the server should accept the certificate");
        assert_eq!(out, "ran: journalctl -n 5|src: 127.0.0.1");
        assert!(!pty, "no permit-pty extension, no terminal");
    }

    #[tokio::test]
    async fn host_refuses_a_certificate_from_another_ca() {
        let addr = start(&key(1)).await;
        let rogue = key(2);
        let issued = issue_with_ca(
            &rogue,
            "id",
            Duration::from_secs(60),
            None,
            SystemTime::now(),
        )
        .unwrap();
        assert!(!login(addr, AGENT_PRINCIPAL, &issued).await.unwrap().0);
    }

    #[tokio::test]
    async fn host_refuses_an_expired_certificate() {
        let ca = key(1);
        let addr = start(&ca).await;
        let past = SystemTime::now() - Duration::from_secs(7200);
        let issued = issue_with_ca(&ca, "id", Duration::from_secs(120), None, past).unwrap();
        assert!(!login(addr, AGENT_PRINCIPAL, &issued).await.unwrap().0);
    }

    #[tokio::test]
    async fn host_refuses_other_accounts() {
        let ca = key(1);
        let addr = start(&ca).await;
        let issued =
            issue_with_ca(&ca, "id", Duration::from_secs(60), None, SystemTime::now()).unwrap();
        assert!(!login(addr, "root", &issued).await.unwrap().0);
    }
}
