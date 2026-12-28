use super::audit::audit_query_pairs;
use super::error::org_route;
use super::http::TeamsClient;
use super::mock::mock_server;
use super::*;
use bssh_teams_proto::api::{
    ApiError, AuditKind, AuditListQuery, AuditOrder, AuditRecord, ChallengeResponse,
    CreateAccountRequest, EmailCodeRequest, EmailCodeResponse, ErrorCode, NewDevice, OrgInfo,
    OrgOwner, OrgRole, TokenResponse,
};
use bssh_teams_proto::wire::{PublicKey32, Signature64};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use std::sync::Arc;
use uuid::Uuid;

use bssh_teams_proto::wire::Fixed;

struct FakeSigner;
impl AuthSigner for FakeSigner {
    fn sign_challenge(&self, _: Uuid, _: Uuid, _: &PublicKey32) -> Signature64 {
        Fixed([9u8; 64])
    }
}

#[test]
fn url_policy() {
    for ok in [
        "https://teams.example.com",
        "https://teams.example.com/base/",
        "http://localhost:8080",
        "http://127.0.0.1:9000",
        "http://[::1]:9000",
    ] {
        assert!(validate_server_url(ok).is_ok(), "{ok}");
    }
    for bad in [
        "http://teams.example.com",
        "http://localhost.evil.com",
        "http://127.0.0.1.evil.com",
        "http://127.0.0.1@evil.com",
        "http://10.0.0.5",
        "ftp://localhost",
        "https://user:pw@teams.example.com",
        "not a url",
    ] {
        assert!(validate_server_url(bad).is_err(), "{bad}");
    }
    assert!(matches!(
        validate_server_url("http://teams.example.com"),
        Err(TeamsError::InsecureUrl(_))
    ));
}

#[test]
fn client_refuses_plain_http_to_remote_host() {
    let r = TeamsClient::new(
        "http://teams.example.com",
        Uuid::new_v4(),
        Arc::new(FakeSigner),
    );
    assert!(matches!(r, Err(TeamsError::InsecureUrl(_))));
}

fn challenge_json() -> String {
    serde_json::to_string(&ChallengeResponse {
        challenge_id: Uuid::new_v4(),
        nonce: Fixed([1u8; 32]),
        expires_at: Utc::now() + ChronoDuration::seconds(60),
    })
    .unwrap()
}

fn token_json(tok: &str, ttl_secs: i64) -> String {
    serde_json::to_string(&TokenResponse {
        access_token: tok.into(),
        expires_at: Utc::now() + ChronoDuration::seconds(ttl_secs),
    })
    .unwrap()
}

fn record(device: u8, seq: u64, received_secs: i64) -> AuditRecord {
    use bssh_teams_proto::api::{AuditEvent, AuditKind};
    AuditRecord {
        event: AuditEvent {
            event_id: Uuid::new_v4(),
            team_id: Uuid::from_bytes([1; 16]),
            device_id: Uuid::from_bytes([device; 16]),
            seq,
            kind: AuditKind::SessionStart,
            entry_id: None,
            occurred_at: DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
            prev_hash: Fixed::ZERO,
            signature: Fixed::ZERO,
            actor: None,
            detail: None,
        },
        received_at: DateTime::from_timestamp(received_secs, 0).unwrap(),
        client_ip: None,
    }
}

/// Drive [`walk_audit_pages`] over `pages` (one per request), returning
/// the queries it sent, the records handed to `each` and how it ended.
async fn walk(
    first: AuditListQuery,
    pages: Vec<Vec<AuditRecord>>,
    stop_after: Option<usize>,
) -> (Vec<AuditListQuery>, usize, AuditWalk) {
    let sent = std::cell::RefCell::new(Vec::new());
    let calls = std::cell::Cell::new(0usize);
    let mut got = 0;
    let end = walk_audit_pages(
        first,
        |q| {
            sent.borrow_mut().push(q);
            let i = calls.get();
            calls.set(i + 1);
            // A server that has no more pages repeats nothing: empty.
            let page = pages.get(i).cloned().unwrap_or_default();
            async move { Ok(page) }
        },
        |page| {
            got += page.len();
            stop_after.is_none_or(|n| got < n)
        },
    )
    .await
    .unwrap();
    (sent.into_inner(), got, end)
}

#[tokio::test]
async fn chain_walk_follows_the_cursor_and_stops_on_a_short_page() {
    let first = AuditListQuery {
        order: Some(AuditOrder::Chain),
        limit: Some(2),
        ..Default::default()
    };
    let pages = vec![
        vec![record(1, 0, 10), record(1, 1, 11)],
        vec![record(1, 2, 12), record(2, 0, 13)],
        vec![record(2, 1, 14)],
        vec![record(9, 9, 99)], // never asked for
    ];
    let (sent, got, end) = walk(first, pages, None).await;
    assert_eq!((got, end), (5, AuditWalk::Finished));
    assert_eq!(sent.len(), 3);
    assert_eq!((sent[0].after_device_id, sent[0].after_seq), (None, None));
    assert_eq!(sent[1].after_device_id, Some(Uuid::from_bytes([1; 16])));
    assert_eq!(sent[1].after_seq, Some(1));
    assert_eq!(sent[2].after_device_id, Some(Uuid::from_bytes([2; 16])));
    assert_eq!(sent[2].after_seq, Some(0));
    assert!(sent.iter().all(|q| q.limit == Some(2)));
}

#[tokio::test]
async fn full_last_page_costs_one_empty_request_then_stops() {
    let first = AuditListQuery {
        limit: Some(2),
        ..Default::default()
    };
    let pages = vec![vec![record(1, 5, 20), record(1, 4, 19)]];
    let (sent, got, end) = walk(first, pages, None).await;
    assert_eq!((got, end, sent.len()), (2, AuditWalk::Finished, 2));
    assert_eq!(sent[1].before_seq, Some(4));
    assert_eq!(sent[1].before_received_at, DateTime::from_timestamp(19, 0));
}

#[tokio::test]
async fn newest_walk_stops_when_a_page_does_not_advance() {
    // An old server ignores the cursor and sends the first page again.
    let first = AuditListQuery {
        limit: Some(2),
        ..Default::default()
    };
    let page = vec![record(1, 5, 20), record(1, 4, 19)];
    let (sent, got, end) = walk(first, vec![page.clone(), page.clone(), page], None).await;
    assert_eq!(end, AuditWalk::Stalled);
    assert_eq!(sent.len(), 2, "asks once more, then gives up");
    assert_eq!(got, 2, "the repeated page is not handed over twice");
}

#[tokio::test]
async fn chain_walk_stops_when_a_page_does_not_advance() {
    let first = AuditListQuery {
        order: Some(AuditOrder::Chain),
        limit: Some(2),
        ..Default::default()
    };
    let page = vec![record(1, 0, 10), record(1, 1, 11)];
    let (sent, got, end) = walk(first, vec![page.clone(), page], None).await;
    assert_eq!((got, end, sent.len()), (2, AuditWalk::Stalled, 2));
}

#[tokio::test]
async fn walk_stops_when_the_caller_has_enough() {
    let first = AuditListQuery {
        limit: Some(2),
        ..Default::default()
    };
    let pages = vec![
        vec![record(1, 5, 20), record(1, 4, 19)],
        vec![record(1, 3, 18), record(1, 2, 17)],
    ];
    let (sent, got, end) = walk(first, pages, Some(2)).await;
    assert_eq!((got, end, sent.len()), (2, AuditWalk::Stopped, 1));
}

#[test]
fn audit_query_is_sent_as_the_protocol_names_it() {
    let device = Uuid::from_bytes([4; 16]);
    let q = AuditListQuery {
        kind: Some(AuditKind::VaultRead),
        actor: Some("ci bot".into()),
        limit: Some(50),
        order: Some(AuditOrder::Newest),
        before_received_at: DateTime::from_timestamp(1_700_000_000, 0),
        before_device_id: Some(device),
        before_seq: Some(7),
        ..Default::default()
    };
    let mut pairs = audit_query_pairs(&q).unwrap();
    pairs.sort();
    let get = |k: &str| pairs.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    assert_eq!(get("kind"), Some("vault_read"));
    assert_eq!(get("actor"), Some("ci bot"));
    assert_eq!(get("limit"), Some("50"));
    assert_eq!(get("order"), Some("newest"));
    assert_eq!(get("before_seq"), Some("7"));
    assert_eq!(get("before_device_id"), Some(device.to_string().as_str()));
    assert_eq!(get("before_received_at"), Some("2023-11-14T22:13:20Z"));
    assert_eq!(pairs.len(), 7, "unset fields are not sent: {pairs:?}");
}

#[tokio::test]
async fn revoke_device_sends_delete_and_quota_is_not_transient() {
    let device = Uuid::from_u128(5);
    let quota = serde_json::to_string(&ApiError {
        code: ErrorCode::AuditQuotaExceeded,
        message: "audit storage is full".into(),
    })
    .unwrap();
    let (url, seen) = mock_server(move |i| match i {
        0 => (200, challenge_json()),
        1 => (200, token_json("t", 3600)),
        2 => (204, String::new()),
        _ => (403, quota.clone()),
    })
    .await;
    let client = TeamsClient::new(&url, Uuid::new_v4(), Arc::new(FakeSigner)).unwrap();
    client.revoke_device(device).await.unwrap();
    let err = client
        .list_audit(Uuid::nil(), &AuditListQuery::default())
        .await
        .unwrap_err();
    assert!(
        err.is_audit_quota_exceeded() && !err.is_transient(),
        "{err}"
    );
    let seen = seen.lock().unwrap();
    assert!(
        seen[2].starts_with("DELETE /v1/devices/00000000-0000-0000-0000-000000000005 HTTP/1.1"),
        "{}",
        seen[2]
    );
    assert!(
        seen[3].starts_with("GET /v1/teams/00000000-0000-0000-0000-000000000000/audit HTTP/1.1"),
        "{}",
        seen[3]
    );
}

mod cases;
