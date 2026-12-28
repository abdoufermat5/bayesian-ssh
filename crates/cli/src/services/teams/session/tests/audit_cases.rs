use super::*;
use crate::services::teams::client::mock::mock_server;

// ── Audit verification and device revocation ────────────────────────────

use bssh_teams_proto::api::{AuditEvent, AuditRecord};
use bssh_teams_proto::layout::{AUDIT_GENESIS, audit_event_hash};

const MY_DEVICE: u128 = 6;

/// An unlocked admin session on `url`, with its identity and team stored.
fn admin_session<'a>(
    store: &'a TeamsStore,
    config: &'a AppConfig,
    keys: &Arc<DeviceKeys>,
    url: &str,
    team_id: Uuid,
) -> Session<'a> {
    store
        .database()
        .conn
        .execute(
            "INSERT INTO teams_identity (id, server_url, email, account_id, device_id, created_at)
             VALUES (1, ?1, 'ana@example.com', ?2, ?3, '2026-01-01T00:00:00Z')",
            params![
                url,
                Uuid::from_u128(5).to_string(),
                Uuid::from_u128(MY_DEVICE).to_string()
            ],
        )
        .unwrap();
    store
        .save_sealed_device_keys(
            Uuid::from_u128(MY_DEVICE),
            &keys.seal("pw pw pw pw").unwrap(),
        )
        .unwrap();
    store
        .upsert_team(&TeamLocal {
            team_id,
            server_url: url.to_string(),
            account_id: Uuid::from_u128(5),
            device_id: Uuid::from_u128(MY_DEVICE),
            trust_root_ed25519: keys.ed25519_public(),
            last_pulled_revision: 0,
            created_at: Utc::now(),
        })
        .unwrap();
    Session::with_keys(store, config, keys.clone()).unwrap()
}

fn json_challenge() -> String {
    serde_json::to_string(&bssh_teams_proto::api::ChallengeResponse {
        challenge_id: Uuid::new_v4(),
        nonce: Fixed([1u8; 32]),
        expires_at: Utc::now() + chrono::Duration::seconds(60),
    })
    .unwrap()
}

fn json_token() -> String {
    serde_json::to_string(&bssh_teams_proto::api::TokenResponse {
        access_token: "t".into(),
        expires_at: Utc::now() + chrono::Duration::seconds(3600),
    })
    .unwrap()
}

/// `n` correctly signed and chained events of `keys`' device.
fn signed_chain(team: Uuid, device: Uuid, keys: &DeviceKeys, n: u64) -> Vec<AuditRecord> {
    let mut prev = AUDIT_GENESIS;
    (0..n)
        .map(|seq| {
            let mut event = AuditEvent {
                event_id: Uuid::new_v4(),
                team_id: team,
                device_id: device,
                seq,
                kind: AuditKind::SessionStart,
                entry_id: None,
                occurred_at: DateTime::from_timestamp(1_700_000_000 + seq as i64, 0).unwrap(),
                prev_hash: prev,
                signature: Fixed::ZERO,
                actor: None,
                detail: None,
            };
            crypto::sign_audit_event(&mut event, keys);
            prev = audit_event_hash(&event);
            AuditRecord {
                event,
                received_at: DateTime::from_timestamp(1_700_000_100 + seq as i64, 0).unwrap(),
                client_ip: None,
            }
        })
        .collect()
}

fn admin_team_json(team_id: Uuid) -> String {
    serde_json::to_string(&TeamInfo {
        team_id,
        seats: 5,
        member_count: 1,
        current_key_version: 1,
        rotation_required: false,
        my_role: Role::Admin,
        created_at: Utc::now(),
        org_id: None,
    })
    .unwrap()
}

fn admin_members_json(keys: &DeviceKeys) -> String {
    serde_json::to_string(&vec![Member {
        member_id: Uuid::from_u128(1),
        account_id: Uuid::from_u128(5),
        email: "ana@example.com".into(),
        role: Role::Admin,
        kind: MemberKind::Human,
        devices: vec![DeviceInfo {
            device_id: Uuid::from_u128(MY_DEVICE),
            account_id: Uuid::from_u128(5),
            name: "laptop".into(),
            x25519_public: keys.x25519_public(),
            ed25519_public: keys.ed25519_public(),
            created_at: Utc::now(),
            revoked_at: None,
        }],
        joined_at: Utc::now(),
    }])
    .unwrap()
}

#[tokio::test]
async fn audit_verifies_the_whole_log_whatever_is_listed() {
    let dir = tempfile::tempdir().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("bssh.db"),
        ..AppConfig::default()
    };
    let store = TeamsStore::open(&config).unwrap();
    let team_id = Uuid::from_u128(9);
    let device = Uuid::from_u128(MY_DEVICE);
    // The admin's own keys sign the log, so build the fixture around them.
    let keys = Arc::new(DeviceKeys::generate());
    let log = signed_chain(team_id, device, &keys, 5);
    let newest: Vec<_> = log.iter().rev().take(2).cloned().collect();
    // The server lost event 2 of the chain, far behind the listed window.
    let mut chain_page = log.clone();
    chain_page.remove(2);
    let (listing, chain) = (
        serde_json::to_string(&newest).unwrap(),
        serde_json::to_string(&chain_page).unwrap(),
    );
    let (team, members) = (admin_team_json(team_id), admin_members_json(&keys));
    let (url, seen) = mock_server(move |i| match i {
        0 => (200, json_challenge()),
        1 => (200, json_token()),
        2 => (200, team.clone()),
        3 => (200, members.clone()),
        4 => (200, "[]".to_string()), // keys: no team key here, hosts stay unnamed
        5 => (200, listing.clone()),
        _ => (200, chain.clone()),
    })
    .await;
    let s = admin_session(&store, &config, &keys, &url, team_id);

    let audit = s
        .audit(
            team_id,
            AuditQuery {
                limit: Some(2),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    assert_eq!(audit.lines.len(), 2, "the listing honors the limit");
    assert!(!audit.complete, "and says it stopped there");
    assert!(
        !audit.is_clean(),
        "the deletion is found: {:?}",
        audit.problems
    );
    assert_eq!(
        audit.problems,
        vec![format!("device {device}: events 2 to 2 are missing")]
    );
    assert_eq!(audit.verified_events, 4);
    assert_eq!(audit.chains.len(), 1);

    let seen = seen.lock().unwrap();
    assert!(seen[5].contains("limit=2"), "{}", seen[5]);
    assert!(!seen[5].contains("order="), "{}", seen[5]);
    assert!(seen[6].contains("order=chain"), "{}", seen[6]);
    assert!(seen[6].contains("limit=1000"), "{}", seen[6]);
    assert!(!seen[6].contains("since="), "no filter on the chain read");
}

#[tokio::test]
async fn revoking_this_device_removes_the_local_identity() {
    let dir = tempfile::tempdir().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("bssh.db"),
        ..AppConfig::default()
    };
    let store = TeamsStore::open(&config).unwrap();
    let not_found = r#"{"code":"not_found","message":"no such device"}"#.to_string();
    let (url, seen) = mock_server(move |i| match i {
        0 => (200, json_challenge()),
        1 => (200, json_token()),
        2 => (404, not_found.clone()),
        _ => (204, String::new()),
    })
    .await;
    let keys = Arc::new(DeviceKeys::generate());
    let s = admin_session(&store, &config, &keys, &url, Uuid::from_u128(9));

    // A device the caller can't see: a plain message, identity untouched.
    let other = Uuid::from_u128(77);
    let err = s.revoke_device(other).await.unwrap_err().to_string();
    assert!(
        err.contains("no device") && err.contains("you can revoke"),
        "{err}"
    );
    assert!(load_identity(store.database()).unwrap().is_some());

    // This machine's own device: revoked, then forgotten here.
    assert!(s.revoke_device(Uuid::from_u128(MY_DEVICE)).await.unwrap());
    assert!(load_identity(store.database()).unwrap().is_none());
    assert!(
        store
            .sealed_device_keys(Uuid::from_u128(MY_DEVICE))
            .unwrap()
            .is_none()
    );
    let seen = seen.lock().unwrap();
    assert!(
        seen[2].starts_with(&format!("DELETE /v1/devices/{other} ")),
        "{}",
        seen[2]
    );
    assert!(
        seen[3].starts_with(&format!(
            "DELETE /v1/devices/{} ",
            Uuid::from_u128(MY_DEVICE)
        )),
        "{}",
        seen[3]
    );
}
