use super::fake::*;
use super::*;
use crate::services::ai::types::Tier;
use std::time::Instant;

fn payload(needed: u8, tier: Tier) -> RelayRequestPayload {
    RelayRequestPayload {
        v: 1,
        agent: "deployer".into(),
        required_approvals: needed,
        request: approval("r1", tier),
    }
}

fn deadline(secs: u64) -> Instant {
    Instant::now() + Duration::from_secs(secs)
}

#[tokio::test]
async fn request_round_trips_and_one_approval_is_enough() {
    let c = cast(&[("alice@x.io", Uuid::new_v4()), ("bob@x.io", Uuid::new_v4())]);
    let admin_peers: Vec<Peer> = c.admins.iter().map(|(p, _)| p.clone()).collect();
    let rid = Uuid::new_v4();
    let hash = c
        .agent
        .1
        .send_request(
            rid,
            &payload(1, Tier::OutOfBand),
            &admin_peers,
            Duration::from_secs(300),
        )
        .await
        .unwrap();

    // Both admins see it; the agent does not (not a recipient).
    let (alice, bob) = (&c.admins[0], &c.admins[1]);
    let (reqs, _) = alice
        .1
        .pending_requests(std::slice::from_ref(&c.agent.0), 0, 0)
        .await
        .unwrap();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].payload.request.request_id, "r1");
    assert_eq!(reqs[0].request_hash, hash);
    assert_eq!(
        bob.1
            .pending_requests(std::slice::from_ref(&c.agent.0), 0, 0)
            .await
            .unwrap()
            .0
            .len(),
        1
    );
    assert!(
        c.agent
            .1
            .pending_requests(std::slice::from_ref(&c.agent.0), 0, 0)
            .await
            .unwrap()
            .0
            .is_empty()
    );
    // A request from a device the admin doesn't know is dropped.
    assert!(
        alice
            .1
            .pending_requests(&[], 0, 0)
            .await
            .unwrap()
            .0
            .is_empty()
    );

    alice
        .1
        .send_decision(
            &reqs[0],
            ApprovalAnswer::Approve,
            "alice@x.io",
            None,
            None,
            &admin_peers,
        )
        .await
        .unwrap();
    let v = c
        .agent
        .1
        .wait_verdict(rid, &hash, &admin_peers, 1, deadline(5))
        .await
        .unwrap();
    assert_eq!(
        v,
        Verdict::Approved {
            by: vec!["alice@x.io".into()],
            grant: None
        }
    );
    // Bob saw alice's decision too (it was addressed to him).
    let seen = bob.1.seen_decisions(&admin_peers).await.unwrap();
    assert!(seen.iter().any(|(r, _)| *r == rid));
}

#[tokio::test]
async fn denial_wins_and_carries_the_reason() {
    let c = cast(&[("alice@x.io", Uuid::new_v4())]);
    let admins = vec![c.admins[0].0.clone()];
    let rid = Uuid::new_v4();
    let hash = c
        .agent
        .1
        .send_request(
            rid,
            &payload(1, Tier::OutOfBand),
            &admins,
            Duration::from_secs(60),
        )
        .await
        .unwrap();
    let (reqs, _) = c.admins[0]
        .1
        .pending_requests(std::slice::from_ref(&c.agent.0), 0, 0)
        .await
        .unwrap();
    c.admins[0]
        .1
        .send_decision(
            &reqs[0],
            ApprovalAnswer::Deny,
            "alice@x.io",
            Some("not now".into()),
            None,
            &admins,
        )
        .await
        .unwrap();
    let v = c
        .agent
        .1
        .wait_verdict(rid, &hash, &admins, 1, deadline(5))
        .await
        .unwrap();
    assert_eq!(
        v,
        Verdict::Denied {
            by: "alice@x.io".into(),
            reason: Some("not now".into())
        }
    );
}

#[tokio::test]
async fn two_person_needs_two_distinct_accounts() {
    let alice_account = Uuid::new_v4();
    // alice has two devices: two approvals from one person are one approval.
    let mut c = cast(&[("alice@x.io", alice_account), ("bob@x.io", Uuid::new_v4())]);
    let k = DeviceKeys::generate();
    let alice2 = peer("alice@x.io", alice_account, &k);
    let alice2_ep = endpoint(&c.relay, c.team, &alice2, k);
    c.admins.push((alice2, alice2_ep));
    let admin_peers: Vec<Peer> = c.admins.iter().map(|(p, _)| p.clone()).collect();
    let rid = Uuid::new_v4();
    let hash = c
        .agent
        .1
        .send_request(
            rid,
            &payload(2, Tier::TwoPerson),
            &admin_peers,
            Duration::from_secs(60),
        )
        .await
        .unwrap();
    let senders = [c.agent.0.clone()];

    let (reqs, _) = c.admins[0]
        .1
        .pending_requests(&senders, 0, 0)
        .await
        .unwrap();
    c.admins[0]
        .1
        .send_decision(
            &reqs[0],
            ApprovalAnswer::Approve,
            "alice@x.io",
            None,
            None,
            &admin_peers,
        )
        .await
        .unwrap();
    let (reqs2, _) = c.admins[2]
        .1
        .pending_requests(&senders, 0, 0)
        .await
        .unwrap();
    c.admins[2]
        .1
        .send_decision(
            &reqs2[0],
            ApprovalAnswer::Approve,
            "alice@x.io",
            None,
            None,
            &admin_peers,
        )
        .await
        .unwrap();
    // Same person twice: still waiting.
    let v = c
        .agent
        .1
        .wait_verdict(
            rid,
            &hash,
            &admin_peers,
            2,
            Instant::now() + Duration::from_millis(300),
        )
        .await
        .unwrap();
    assert_eq!(v, Verdict::Expired);

    let (reqs3, _) = c.admins[1]
        .1
        .pending_requests(&senders, 0, 0)
        .await
        .unwrap();
    c.admins[1]
        .1
        .send_decision(
            &reqs3[0],
            ApprovalAnswer::Approve,
            "bob@x.io",
            None,
            None,
            &admin_peers,
        )
        .await
        .unwrap();
    let v = c
        .agent
        .1
        .wait_verdict(rid, &hash, &admin_peers, 2, deadline(5))
        .await
        .unwrap();
    match v {
        Verdict::Approved { by, .. } => assert_eq!(by, vec!["alice@x.io", "bob@x.io"]),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn decisions_from_unpinned_or_mismatched_sources_are_ignored() {
    let c = cast(&[("alice@x.io", Uuid::new_v4())]);
    let admins = vec![c.admins[0].0.clone()];
    let rid = Uuid::new_v4();
    let hash = c
        .agent
        .1
        .send_request(
            rid,
            &payload(1, Tier::OutOfBand),
            &admins,
            Duration::from_secs(60),
        )
        .await
        .unwrap();

    // An attacker (e.g. a server-injected device) addresses a decision to the agent.
    let evil_keys = DeviceKeys::generate();
    let evil = peer("evil@x.io", Uuid::new_v4(), &evil_keys);
    let evil_ep = endpoint(&c.relay, c.team, &evil, evil_keys);
    let fake = IncomingRequest {
        seq: 1,
        message_id: Uuid::new_v4(),
        relay_request_id: rid,
        sender: c.agent.0.clone(),
        expires_at: Utc::now() + chrono::Duration::minutes(1),
        payload: payload(1, Tier::OutOfBand),
        request_hash: hash.clone(),
    };
    evil_ep
        .send_decision(&fake, ApprovalAnswer::Approve, "evil@x.io", None, None, &[])
        .await
        .unwrap();

    // A real admin approves a different request (hash mismatch).
    let (reqs, _) = c.admins[0]
        .1
        .pending_requests(std::slice::from_ref(&c.agent.0), 0, 0)
        .await
        .unwrap();
    let mut other = reqs[0].clone();
    other.request_hash = "deadbeef".into();
    c.admins[0]
        .1
        .send_decision(
            &other,
            ApprovalAnswer::Approve,
            "alice@x.io",
            None,
            None,
            &[],
        )
        .await
        .unwrap();

    let v = c
        .agent
        .1
        .wait_verdict(
            rid,
            &hash,
            &admins,
            1,
            Instant::now() + Duration::from_millis(300),
        )
        .await
        .unwrap();
    assert_eq!(v, Verdict::Expired);
}

#[tokio::test]
async fn transient_poll_errors_are_retried_and_nothing_expires() {
    let c = cast(&[("alice@x.io", Uuid::new_v4())]);
    let admins = vec![c.admins[0].0.clone()];
    let rid = Uuid::new_v4();
    let hash = c
        .agent
        .1
        .send_request(
            rid,
            &payload(1, Tier::OutOfBand),
            &admins,
            Duration::from_secs(60),
        )
        .await
        .unwrap();
    let (reqs, _) = c.admins[0]
        .1
        .pending_requests(std::slice::from_ref(&c.agent.0), 0, 0)
        .await
        .unwrap();
    c.admins[0]
        .1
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
    *c.relay.fail_polls.lock().unwrap() = 1;
    let v = c
        .agent
        .1
        .wait_verdict(rid, &hash, &admins, 1, deadline(10))
        .await
        .unwrap();
    assert!(matches!(v, Verdict::Approved { .. }));
}

#[tokio::test]
async fn sending_needs_an_admin_and_an_expiry_is_capped() {
    let c = cast(&[]);
    assert!(
        c.agent
            .1
            .send_request(
                Uuid::new_v4(),
                &payload(1, Tier::OutOfBand),
                &[],
                Duration::from_secs(60)
            )
            .await
            .is_err()
    );
    let c = cast(&[("alice@x.io", Uuid::new_v4())]);
    let admins = vec![c.admins[0].0.clone()];
    c.agent
        .1
        .send_request(
            Uuid::new_v4(),
            &payload(1, Tier::OutOfBand),
            &admins,
            Duration::from_secs(86_400),
        )
        .await
        .unwrap();
    let q = c.relay.queue.lock().unwrap();
    let m = &q[0].1;
    assert!(m.expires_at - m.created_at <= chrono::Duration::seconds(3600));
}
