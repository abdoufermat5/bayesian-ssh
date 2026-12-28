use super::*;

#[test]
fn org_routes_on_legacy_servers() {
    assert!(matches!(
        org_route(TeamsError::Http {
            status: 404,
            body: "no route".into()
        }),
        TeamsError::OrgUnsupported
    ));
    assert!(matches!(
        org_route(TeamsError::Http {
            status: 405,
            body: String::new()
        }),
        TeamsError::OrgUnsupported
    ));
    // A real API error (with its code) is kept: it says something useful.
    let api = TeamsError::Api {
        status: 403,
        error: ApiError {
            code: ErrorCode::Forbidden,
            message: "not an owner".into(),
        },
    };
    assert!(matches!(org_route(api), TeamsError::Api { .. }));
    // A JSON 404 (route missing behind a fallback) is the same as a bare one.
    let api_404 = TeamsError::Api {
        status: 404,
        error: ApiError {
            code: ErrorCode::NotFound,
            message: "no route".into(),
        },
    };
    assert!(matches!(org_route(api_404), TeamsError::OrgUnsupported));
}

#[tokio::test]
async fn org_calls_use_org_routes() {
    let org = OrgInfo {
        org_id: Uuid::from_u128(7),
        my_role: OrgRole::Owner,
        owners: vec![OrgOwner {
            account_id: Uuid::from_u128(8),
            email: "ana@example.com".into(),
        }],
        team_ids: vec![],
        created_at: Utc::now(),
    };
    let org_json = serde_json::to_string(&org).unwrap();
    let owner_json = org_json.clone();
    let (url, seen) = mock_server(move |i| match i {
        0 => (200, challenge_json()),
        1 => (200, token_json("t", 3600)),
        2 => (200, format!("[{org_json}]")),
        3 => (200, owner_json.clone()),
        4 => (
            404,
            "{\"code\":\"not_found\",\"message\":\"no route\"}".into(),
        ),
        _ => (200, "{}".to_string()),
    })
    .await;
    let client = TeamsClient::new(&url, Uuid::new_v4(), Arc::new(FakeSigner)).unwrap();

    assert_eq!(client.list_orgs().await.unwrap()[0].org_id, org.org_id);
    assert_eq!(
        client
            .add_org_owner(org.org_id, "bo@example.com")
            .await
            .unwrap(),
        org
    );
    let err = client.org(org.org_id).await.unwrap_err();
    assert!(matches!(err, TeamsError::OrgUnsupported), "{err}");

    let seen = seen.lock().unwrap();
    assert!(seen[2].starts_with("GET /v1/orgs HTTP/1.1"), "{}", seen[2]);
    assert!(
        seen[3].starts_with("POST /v1/orgs/00000000-0000-0000-0000-000000000007/owners HTTP/1.1"),
        "{}",
        seen[3]
    );
    // The mock records headers only: the body's length proves the request.
    assert!(seen[3].contains("content-length: 26"), "{}", seen[3]);
    assert!(
        seen[4].starts_with("GET /v1/orgs/00000000-0000-0000-0000-000000000007 HTTP/1.1"),
        "{}",
        seen[4]
    );
}

#[test]
fn billing_errors_show_the_server_message_as_is() {
    for code in [
        ErrorCode::PaymentRequired,
        ErrorCode::SeatLimit,
        ErrorCode::Internal,
    ] {
        let err = TeamsError::Api {
            status: 402,
            error: ApiError {
                code,
                message: "the team has no free seat; ask a team admin".into(),
            },
        };
        assert_eq!(
            err.to_string(),
            "the team has no free seat; ask a team admin"
        );
        assert_eq!(
            crate::services::teams::session::explain(&anyhow::Error::new(err)),
            None,
            "{code:?}: no hint replaces the server's text"
        );
    }
    let other = TeamsError::Api {
        status: 409,
        error: ApiError {
            code: ErrorCode::Conflict,
            message: "taken".into(),
        },
    };
    assert!(other.to_string().ends_with(": taken"), "{other}");
}

#[tokio::test]
async fn headers_auth_refresh_on_401_and_api_errors() {
    // Sequence: challenge, token(t1), GET -> 401, challenge, token(t2),
    // GET -> 200, GET -> 409 rotation_required.
    let rot = serde_json::to_string(&ApiError {
        code: ErrorCode::RotationRequired,
        message: "rotate".into(),
    })
    .unwrap();
    let (url, seen) = mock_server(move |i| match i {
        0 | 3 => (200, challenge_json()),
        1 => (200, token_json("t1", 3600)),
        2 => (
            401,
            "{\"code\":\"unauthorized\",\"message\":\"expired\"}".into(),
        ),
        4 => (200, token_json("t2", 3600)),
        5 => (200, "[]".to_string()),
        _ => (409, rot.clone()),
    })
    .await;
    let client = TeamsClient::new(&url, Uuid::new_v4(), Arc::new(FakeSigner)).unwrap();

    assert!(client.list_teams().await.unwrap().is_empty());
    // Token cached: no new challenge for the next call, which errors typed.
    let err = client.team(Uuid::new_v4()).await.unwrap_err();
    assert!(err.is_rotation_required(), "{err}");

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 7, "{seen:#?}");
    for head in seen.iter() {
        let lower = head.to_ascii_lowercase();
        assert!(lower.contains("bssh-protocol: 1"), "{head}");
        assert!(
            lower.contains(&format!(
                "bssh-client-version: {}",
                env!("CARGO_PKG_VERSION")
            )),
            "{head}"
        );
    }
    assert!(seen[2].to_ascii_lowercase().contains("bearer t1"));
    assert!(seen[5].to_ascii_lowercase().contains("bearer t2"));
    assert!(seen[6].to_ascii_lowercase().contains("bearer t2"));
    assert!(!seen[0].to_ascii_lowercase().contains("authorization"));
}

#[tokio::test]
async fn token_near_expiry_is_refreshed() {
    let (url, seen) = mock_server(|i| match i {
        0 | 3 => (200, challenge_json()),
        1 => (200, token_json("short", 30)), // inside the skew window
        4 => (200, token_json("fresh", 3600)),
        _ => (200, "[]".into()),
    })
    .await;
    let client = TeamsClient::new(&url, Uuid::new_v4(), Arc::new(FakeSigner)).unwrap();
    client.list_teams().await.unwrap();
    client.list_teams().await.unwrap();
    let seen = seen.lock().unwrap();
    assert!(
        seen[5].to_ascii_lowercase().contains("bearer fresh"),
        "{seen:#?}"
    );
}

#[tokio::test]
async fn email_code_request_is_unauthenticated_json() {
    let answer = serde_json::to_string(&EmailCodeResponse {
        expires_in_secs: 900,
    })
    .unwrap();
    let (url, seen) = mock_server(move |_| (200, answer.clone())).await;
    let client = TeamsClient::new(&url, Uuid::new_v4(), Arc::new(FakeSigner)).unwrap();

    let req = EmailCodeRequest {
        email: "ana@example.com".into(),
    };
    let resp = client.request_email_code(&req).await.unwrap();
    assert_eq!(resp.expires_in_secs, 900);

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "one request, no auth handshake: {seen:#?}");
    assert!(
        seen[0].starts_with("POST /v1/accounts/email-code HTTP/1.1"),
        "{}",
        seen[0]
    );
    assert!(!seen[0].to_ascii_lowercase().contains("authorization"));
    let body = serde_json::to_string(&req).unwrap();
    assert!(seen[0].contains(&body), "{}", seen[0]);
}

#[tokio::test]
async fn email_verification_errors_keep_their_code() {
    let required = serde_json::to_string(&ApiError {
        code: ErrorCode::EmailVerificationRequired,
        message: "verify your email first".into(),
    })
    .unwrap();
    let invalid = serde_json::to_string(&ApiError {
        code: ErrorCode::InvalidEmailCode,
        message: "that code is wrong or expired".into(),
    })
    .unwrap();
    let (url, _seen) = mock_server(move |i| match i {
        0 => (403, required.clone()),
        _ => (403, invalid.clone()),
    })
    .await;
    let client = TeamsClient::new(&url, Uuid::new_v4(), Arc::new(FakeSigner)).unwrap();
    let req = CreateAccountRequest {
        email: "ana@example.com".into(),
        device: NewDevice {
            name: "laptop".into(),
            x25519_public: Fixed([1u8; 32]),
            ed25519_public: Fixed([2u8; 32]),
        },
        invite_token: None,
        email_code: None,
    };

    let err = client.create_account(&req).await.unwrap_err();
    assert!(err.is_email_verification_required(), "{err}");
    assert!(!err.is_invalid_email_code(), "{err}");
    assert_eq!(err.code(), Some(ErrorCode::EmailVerificationRequired));
    // Still distinguishable in what the user reads.
    assert!(
        err.to_string().contains("EmailVerificationRequired"),
        "{err}"
    );

    let err = client.create_account(&req).await.unwrap_err();
    assert!(err.is_invalid_email_code(), "{err}");
    assert!(!err.is_email_verification_required(), "{err}");
    assert!(err.to_string().contains("InvalidEmailCode"), "{err}");
}
