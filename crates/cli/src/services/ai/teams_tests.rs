use super::*;
use crate::services::ai::types::{Decision, ToolCall, ToolName};
use crate::services::teams::codec::CryptoCodec;
use crate::services::teams::crypto::{self, DeviceKeys, TeamKey};
use crate::services::teams::relay::ApprovalAnswer;
use crate::services::teams::relay::fake::{approval, cast};
use crate::services::teams::store::TeamLocal;
use bssh_teams_proto::api::MemberKind;
use std::collections::HashMap;
use std::sync::Arc;

#[tokio::test]
async fn broker_gets_a_t2_approval_from_one_admin() {
    let c = cast(&[("alice@x.io", Uuid::new_v4())]);
    let admins = vec![c.admins[0].0.clone()];
    let broker = RelayBroker::new(
        c.agent.1,
        "deployer".into(),
        admins.clone(),
        Duration::from_secs(10),
    );
    let admin_ep = c.admins.into_iter().next().unwrap().1;
    let agent_peer = c.agent.0.clone();
    let admin = tokio::spawn(async move {
        let (reqs, _) = admin_ep
            .pending_requests(&[agent_peer], 0, 5)
            .await
            .unwrap();
        assert_eq!(reqs[0].payload.agent, "deployer");
        assert_eq!(reqs[0].payload.required_approvals, 1);
        admin_ep
            .send_decision(
                &reqs[0],
                ApprovalAnswer::Approve,
                "alice@x.io",
                None,
                None,
                &admins,
            )
            .await
            .unwrap();
    });
    let out = broker
        .request(approval("req-1", Tier::OutOfBand))
        .await
        .unwrap();
    admin.await.unwrap();
    assert_eq!(
        out,
        ApprovalOutcome::Approved {
            by: "alice@x.io".into(),
            channel: "teams-relay".into(),
            grant: None
        }
    );
}

#[tokio::test]
async fn broker_t3_needs_two_admins() {
    let c = cast(&[("alice@x.io", Uuid::new_v4()), ("bob@x.io", Uuid::new_v4())]);
    let admins: Vec<Peer> = c.admins.iter().map(|(p, _)| p.clone()).collect();
    let broker = RelayBroker::new(
        c.agent.1,
        "deployer".into(),
        admins.clone(),
        Duration::from_secs(10),
    );
    let agent_peer = c.agent.0.clone();
    let mut tasks = Vec::new();
    for (i, (_, ep)) in c.admins.into_iter().enumerate() {
        let (agent_peer, admins) = (agent_peer.clone(), admins.clone());
        tasks.push(tokio::spawn(async move {
            let (reqs, _) = ep.pending_requests(&[agent_peer], 0, 5).await.unwrap();
            assert_eq!(reqs[0].payload.required_approvals, 2);
            let who = if i == 0 { "alice@x.io" } else { "bob@x.io" };
            ep.send_decision(&reqs[0], ApprovalAnswer::Approve, who, None, None, &admins)
                .await
                .unwrap();
        }));
    }
    let out = broker
        .request(approval("req-2", Tier::TwoPerson))
        .await
        .unwrap();
    for t in tasks {
        t.await.unwrap();
    }
    match out {
        ApprovalOutcome::Approved { by, .. } => {
            assert!(by.contains("alice@x.io") && by.contains("bob@x.io"), "{by}")
        }
        other => panic!("{other:?}"),
    }

    // One pinned admin cannot satisfy T3.
    let c = cast(&[("alice@x.io", Uuid::new_v4())]);
    let broker = RelayBroker::new(
        c.agent.1,
        "d".into(),
        vec![c.admins[0].0.clone()],
        Duration::from_secs(1),
    );
    let out = broker
        .request(approval("req-3", Tier::TwoPerson))
        .await
        .unwrap();
    assert!(matches!(out, ApprovalOutcome::Denied { .. }));
}

#[tokio::test]
async fn broker_denial_and_expiry() {
    let c = cast(&[("alice@x.io", Uuid::new_v4())]);
    let admins = vec![c.admins[0].0.clone()];
    let broker = RelayBroker::new(
        c.agent.1,
        "d".into(),
        admins.clone(),
        Duration::from_millis(400),
    );
    assert_eq!(
        broker
            .request(approval("req-4", Tier::OutOfBand))
            .await
            .unwrap(),
        ApprovalOutcome::Expired
    );

    let c = cast(&[("alice@x.io", Uuid::new_v4())]);
    let admins = vec![c.admins[0].0.clone()];
    let broker = RelayBroker::new(
        c.agent.1,
        "d".into(),
        admins.clone(),
        Duration::from_secs(10),
    );
    let ep = c.admins.into_iter().next().unwrap().1;
    let ap = c.agent.0.clone();
    let t = tokio::spawn(async move {
        let (reqs, _) = ep.pending_requests(&[ap], 0, 5).await.unwrap();
        ep.send_decision(
            &reqs[0],
            ApprovalAnswer::Deny,
            "alice@x.io",
            Some("no".into()),
            None,
            &admins,
        )
        .await
        .unwrap();
    });
    let out = broker
        .request(approval("req-5", Tier::OutOfBand))
        .await
        .unwrap();
    t.await.unwrap();
    assert_eq!(
        out,
        ApprovalOutcome::Denied {
            by: "alice@x.io".into(),
            reason: Some("no".into())
        }
    );
}

#[test]
fn forward_is_a_noop_outside_teams() {
    let dir = tempfile::tempdir().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("t.db"),
        ..Default::default()
    };
    let ev = AiEvent::RunEnded {
        run_id: "r".into(),
        reason: "done".into(),
    };
    forward_event(&config, &ev).unwrap();
    let db = Database::new(&config).unwrap();
    let has: bool = db
        .conn
        .query_row(
            "SELECT count(*) > 0 FROM sqlite_master WHERE name = 'ai_audit_pending'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(!has);
}

#[test]
fn queued_events_become_signed_encrypted_ai_audit_events() {
    let dir = tempfile::tempdir().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("t.db"),
        ..Default::default()
    };
    let store = TeamsStore::open(&config).unwrap();
    let (team, device) = (Uuid::new_v4(), Uuid::new_v4());
    let keys = Arc::new(DeviceKeys::generate());
    store
        .upsert_team(&TeamLocal {
            team_id: team,
            server_url: "https://t.example.com".into(),
            account_id: Uuid::new_v4(),
            device_id: device,
            trust_root_ed25519: keys.ed25519_public(),
            last_pulled_revision: 0,
            created_at: Utc::now(),
        })
        .unwrap();
    let tk = TeamKey::generate(1);
    let codec = CryptoCodec::new(team, device, keys.clone(), vec![tk], HashMap::new()).unwrap();

    let actor = AuditActor {
        kind: MemberKind::Agent,
        name: "deployer".into(),
        on_behalf_of: None,
    };
    let call = AiEvent::Call {
        call: ToolCall {
            run_id: "r1".into(),
            call_id: "c1".into(),
            tool: ToolName::Run,
            host: Some("web-1".into()),
            command: Some("systemctl restart nginx".into()),
            path: None,
            args: serde_json::json!({}),
        },
        decision: Decision::Allow {
            reason: "grant".into(),
        },
    };
    queue_event(store.database(), team, actor.clone(), None, &call).unwrap();
    queue_event(
        store.database(),
        team,
        actor,
        None,
        &AiEvent::RunEnded {
            run_id: "r1".into(),
            reason: "done".into(),
        },
    )
    .unwrap();
    flush_pending(&store, &codec, team).unwrap();
    flush_pending(&store, &codec, team).unwrap();

    let events = store.pending_audit(team, device, 10).unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].kind, AuditKind::AiCall);
    assert_eq!(events[1].kind, AuditKind::AiRun);
    for e in &events {
        assert!(crypto::verify_audit_event(e, &keys.ed25519_public()).is_ok());
        assert_eq!(e.actor.as_ref().unwrap().name, "deployer");
    }
    let wire = serde_json::to_string(&events[0]).unwrap();
    assert!(!wire.contains("systemctl") && !wire.contains("web-1"));
    let plain = codec.open_audit_detail(&events[0]).unwrap();
    let back: AiEvent = serde_json::from_slice(&plain).unwrap();
    assert_eq!(back, call);
    assert_eq!(
        events[1].prev_hash,
        bssh_teams_proto::layout::audit_event_hash(&events[0])
    );
}
