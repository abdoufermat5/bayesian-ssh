use super::*;
use crate::services::teams::agent::AgentCredentialParams;
use crate::services::teams::relay::Peer;

fn cred() -> AgentCredential {
    let agent = DeviceKeys::generate();
    let admin = DeviceKeys::generate();
    AgentCredential::new(
        AgentCredentialParams {
            server_url: "https://teams.example.com".into(),
            team_id: Uuid::new_v4(),
            team_name: "ops".into(),
            agent_name: "deployer".into(),
            account_id: Uuid::new_v4(),
            device_id: Uuid::new_v4(),
            trust_root: admin.ed25519_public(),
            approvers: vec![Peer {
                device_id: Uuid::new_v4(),
                account_id: Uuid::new_v4(),
                label: "alice".into(),
                ed25519: admin.ed25519_public(),
                x25519: admin.x25519_public(),
            }],
            policy: "default".into(),
        },
        &agent,
    )
}

const NOW: i64 = 1_800_000_000;

#[test]
fn token_round_trip_and_expiry() {
    let c = cred();
    let v = TokenVerifier::for_credential(&c).unwrap();
    let t = issue_token(&c, Duration::from_secs(3600), NOW).unwrap();
    let claims = v.verify(&t, NOW + 10).unwrap();
    assert_eq!(claims.agent, "deployer");
    assert_eq!(claims.policy, "default");
    assert_eq!(claims.exp - claims.iat, 3600);
    // Exactly at exp and after: expired. Just before: fine.
    assert!(v.verify(&t, NOW + 3599).is_ok());
    assert_eq!(v.verify(&t, NOW + 3600), Err(TokenError::Expired));
    assert_eq!(v.verify(&t, NOW + 99_999), Err(TokenError::Expired));
    // From the future.
    assert_eq!(v.verify(&t, NOW - 3600), Err(TokenError::NotYetValid));
    // Two tokens differ (jti).
    assert_ne!(t, issue_token(&c, Duration::from_secs(3600), NOW).unwrap());
}

#[test]
fn tampered_foreign_and_malformed_tokens_are_refused() {
    let c = cred();
    let v = TokenVerifier::for_credential(&c).unwrap();
    let t = issue_token(&c, Duration::from_secs(600), NOW).unwrap();

    // Payload swapped for a longer expiry: signature no longer matches.
    let parts: Vec<&str> = t.split('.').collect();
    let mut claims: TokenClaims =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
    claims.exp += 10_000;
    let forged = format!(
        "{}.{}.{}",
        parts[0],
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap()),
        parts[2]
    );
    assert_eq!(v.verify(&forged, NOW), Err(TokenError::BadSignature));

    // Signed by someone else's key.
    let other = cred();
    let theirs = issue_token(&other, Duration::from_secs(600), NOW).unwrap();
    assert_eq!(v.verify(&theirs, NOW), Err(TokenError::BadSignature));

    // Validly signed by the agent key but for another policy or agent.
    let keys = c.device_keys().unwrap();
    for tweak in [
        (|c: &mut TokenClaims| c.policy = "oncall".into()) as fn(&mut TokenClaims),
        |c| c.agent = "other".into(),
        |c| c.team_id = Uuid::new_v4(),
    ] {
        let mut cl: TokenClaims =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
        tweak(&mut cl);
        assert_eq!(
            v.verify(&sign_claims(&keys, &cl).unwrap(), NOW),
            Err(TokenError::WrongScope)
        );
    }

    for bad in ["", "x", "bssh1.a", "bssh1.a.b.c", "jwt.a.b", "bssh1.!!.!!"] {
        assert_eq!(v.verify(bad, NOW), Err(TokenError::Malformed), "{bad}");
    }
}

#[test]
fn ttl_parsing_and_limits() {
    assert_eq!(parse_ttl("30s").unwrap(), Duration::from_secs(30));
    assert_eq!(parse_ttl("15m").unwrap(), Duration::from_secs(900));
    assert_eq!(parse_ttl("1h").unwrap(), Duration::from_secs(3600));
    assert_eq!(parse_ttl("1d").unwrap(), Duration::from_secs(86_400));
    for bad in [
        "",
        "h",
        "0s",
        "2d",
        "10",
        "1w",
        "-5m",
        "18446744073709551615m",
        "18446744073709551615h",
        "18446744073709551615d",
    ] {
        assert!(parse_ttl(bad).is_err(), "{bad}");
    }
    let c = cred();
    assert!(issue_token(&c, Duration::ZERO, NOW).is_err());
    assert!(issue_token(&c, Duration::from_secs(90_000), NOW).is_err());
}

#[test]
fn listen_address_policy() {
    assert!(check_listen("127.0.0.1:8765", Bind::LoopbackOnly).is_ok());
    assert!(check_listen("[::1]:8765", Bind::LoopbackOnly).is_ok());
    assert!(check_listen("0.0.0.0:8765", Bind::LoopbackOnly).is_err());
    assert!(check_listen("10.0.0.5:8765", Bind::AnyAddress).is_ok());
    assert!(check_listen("nope", Bind::LoopbackOnly).is_err());
}

async fn start(state: Arc<GatewayState>, backend: &dyn McpBackend) -> String {
    let ctx = GatewayContext {
        config: AppConfig::default(),
        team_id: state.verifier.team_id,
        agent: state.verifier.agent.clone(),
        policy_name: "default".into(),
        policy: Policy::default(),
        policy_hash: "h".into(),
        broker: Arc::new(NoBroker),
    };
    let app = router(state, backend.router(ctx).unwrap());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

struct NoBroker;
#[async_trait::async_trait]
impl ApprovalBroker for NoBroker {
    async fn request(
        &self,
        _req: super::super::types::ApprovalRequest,
    ) -> Result<super::super::types::ApprovalOutcome> {
        Ok(super::super::types::ApprovalOutcome::Expired)
    }
}

/// A stand-in MCP service that echoes the verified agent from the request.
struct EchoMcp;
impl McpBackend for EchoMcp {
    fn router(&self, ctx: GatewayContext) -> Result<Router> {
        let agent = ctx.agent.clone();
        Ok(Router::new().route(
            "/ping",
            get(
                move |axum::Extension(c): axum::Extension<TokenClaims>| async move {
                    format!("{agent}:{}", c.agent)
                },
            ),
        ))
    }
}

#[tokio::test]
async fn gateway_rejects_bad_tokens_and_serves_good_ones() {
    let c = cred();
    let state = GatewayState::new(TokenVerifier::for_credential(&c).unwrap());
    let base = start(state.clone(), &EchoMcp).await;
    let _ = rustls::crypto::ring::default_provider().install_default();
    let _ = rustls::crypto::ring::default_provider().install_default();
    let http = reqwest::Client::new();
    let now = chrono::Utc::now().timestamp();

    // Health is open.
    assert_eq!(
        http.get(format!("{base}/healthz"))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    // No token, junk, wrong key, expired: 401.
    let get = |tok: Option<String>| {
        let mut r = http.get(format!("{base}/mcp/ping"));
        if let Some(t) = tok {
            r = r.bearer_auth(t);
        }
        r.send()
    };
    assert_eq!(get(None).await.unwrap().status(), 401);
    assert_eq!(get(Some("junk".into())).await.unwrap().status(), 401);
    let foreign = issue_token(&cred(), Duration::from_secs(60), now).unwrap();
    assert_eq!(get(Some(foreign)).await.unwrap().status(), 401);
    let expired = issue_token(&c, Duration::from_secs(60), now - 3600).unwrap();
    assert_eq!(get(Some(expired)).await.unwrap().status(), 401);

    // A good token reaches the MCP layer, which sees the verified claims.
    let good = issue_token(&c, Duration::from_secs(60), now).unwrap();
    let ok = get(Some(good.clone())).await.unwrap();
    assert_eq!(ok.status(), 200);
    assert_eq!(ok.text().await.unwrap(), "deployer:deployer");

    // The kill switch refuses even a good token.
    state.revoked.store(true, Ordering::Relaxed);
    assert_eq!(get(Some(good)).await.unwrap().status(), 403);
}

#[tokio::test]
async fn unwired_mcp_answers_501_after_auth() {
    let c = cred();
    let state = GatewayState::new(TokenVerifier::for_credential(&c).unwrap());
    let base = start(state, &UnwiredMcp).await;
    let _ = rustls::crypto::ring::default_provider().install_default();
    let _ = rustls::crypto::ring::default_provider().install_default();
    let http = reqwest::Client::new();
    let anon = http.post(format!("{base}/mcp")).send().await.unwrap();
    assert_eq!(anon.status(), 401);
    let tok = issue_token(&c, Duration::from_secs(60), chrono::Utc::now().timestamp()).unwrap();
    let r = http
        .post(format!("{base}/mcp"))
        .bearer_auth(tok)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 501);
}

#[test]
fn warns_when_scope_tags_come_from_an_untrusted_team_source() {
    let mut policy = Policy::default();
    assert!(untrusted_scope_tags_warning(&policy, Some("acme"), &[]).is_none());
    policy.scope.tags = vec![super::super::policy::ALL_HOSTS.into()];
    assert!(untrusted_scope_tags_warning(&policy, Some("acme"), &[]).is_none());
    policy.scope.tags.push("staging".into());
    let w = untrusted_scope_tags_warning(&policy, Some("acme"), &[]).expect("warning");
    assert!(w.contains("staging") && w.contains("'acme'"), "{w}");
    assert!(w.contains("ai.trusted_tag_sources"), "{w}");
    assert!(untrusted_scope_tags_warning(&policy, Some("acme"), &["acme".into()]).is_none());
    assert!(untrusted_scope_tags_warning(&policy, None, &["acme".into()]).is_some());
}
