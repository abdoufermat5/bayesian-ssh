use super::*;
use crate::services::teams::crypto::{DeviceKeys, sign_audit_event};
use bssh_teams_proto::api::{AuditEvent, AuditKind};
use bssh_teams_proto::wire::Fixed;
use chrono::{TimeZone, Utc};

struct Device {
    id: Uuid,
    keys: DeviceKeys,
}

fn device() -> Device {
    Device {
        id: Uuid::new_v4(),
        keys: DeviceKeys::generate(),
    }
}

/// A correctly signed, correctly chained run of `n` events.
fn chain(team: Uuid, d: &Device, n: u64) -> Vec<AuditRecord> {
    let mut prev = AUDIT_GENESIS;
    (0..n)
        .map(|seq| {
            let mut event = AuditEvent {
                event_id: Uuid::new_v4(),
                team_id: team,
                device_id: d.id,
                seq,
                kind: AuditKind::SessionStart,
                entry_id: Some(Uuid::new_v4()),
                occurred_at: Utc
                    .timestamp_millis_opt(1_700_000_000_000 + seq as i64)
                    .unwrap(),
                prev_hash: prev,
                signature: Fixed::ZERO,
                actor: None,
                detail: None,
            };
            sign_audit_event(&mut event, &d.keys);
            prev = audit_event_hash(&event);
            AuditRecord {
                event,
                received_at: Utc::now(),
                client_ip: Some("127.0.0.1".into()),
            }
        })
        .collect()
}

fn authors(ds: &[&Device]) -> HashMap<Uuid, PublicKey32> {
    ds.iter().map(|d| (d.id, d.keys.ed25519_public())).collect()
}

/// The server's chain order: devices ascending, `seq` ascending.
fn in_chain_order(mut log: Vec<AuditRecord>) -> Vec<AuditRecord> {
    log.sort_by_key(|r| (r.event.device_id, r.event.seq));
    log
}

fn run(
    team: Uuid,
    log: &[AuditRecord],
    authors: &HashMap<Uuid, PublicKey32>,
) -> (Vec<EventCheck>, ChainReport) {
    let mut v = ChainVerifier::new(team, authors);
    let checks = log.iter().map(|r| v.push(r)).collect();
    (checks, v.finish())
}

#[test]
fn clean_log_verifies() {
    let team = Uuid::new_v4();
    let (a, b) = (device(), device());
    let mut log = chain(team, &a, 3);
    log.extend(chain(team, &b, 2));
    let (_, report) = run(team, &in_chain_order(log), &authors(&[&a, &b]));
    assert!(report.is_clean(), "{:?}", report.problems);
    assert_eq!(report.chains.len(), 2);
    assert!(report.chains.iter().all(|c| c.from_genesis()));
    let mut events: Vec<_> = report.chains.iter().map(|c| c.events).collect();
    events.sort();
    assert_eq!(events, vec![2, 3]);
}

#[test]
fn altered_event_fails_its_signature() {
    let team = Uuid::new_v4();
    let a = device();
    let mut log = chain(team, &a, 2);
    log[1].event.kind = AuditKind::VaultWrite;
    let (checks, report) = run(team, &log, &authors(&[&a]));
    assert_eq!(checks[1], EventCheck::BadSignature);
    assert_eq!(report.invalid_events, 1);
    assert!(!report.is_clean());
}

#[test]
fn deleted_event_is_a_gap() {
    let team = Uuid::new_v4();
    let a = device();
    let mut log = chain(team, &a, 4);
    log.remove(2);
    let (_, report) = run(team, &log, &authors(&[&a]));
    assert_eq!(
        report.problems,
        vec![ChainProblem::Gap {
            device_id: a.id,
            after: 1,
            next: 3
        }]
    );
}

#[test]
fn fork_breaks_the_link() {
    // A device that signs an event not chained to its previous one (e.g. a
    // rewritten history) is caught even though each signature is valid.
    let team = Uuid::new_v4();
    let a = device();
    let mut log = chain(team, &a, 3);
    log[2].event.prev_hash = Fixed([7; 32]);
    sign_audit_event(&mut log[2].event, &a.keys);
    let (_, report) = run(team, &log, &authors(&[&a]));
    assert_eq!(
        report.problems,
        vec![ChainProblem::BrokenLink {
            device_id: a.id,
            seq: 2
        }]
    );
}

#[test]
fn unknown_device_and_wrong_team_are_flagged() {
    let team = Uuid::new_v4();
    let (a, stranger) = (device(), device());
    let mut log = chain(team, &a, 1);
    log.extend(chain(team, &stranger, 1));
    log.extend(chain(Uuid::new_v4(), &a, 1));
    let (mut checks, report) = run(team, &log, &authors(&[&a]));
    checks.sort_by_key(|c| format!("{c:?}"));
    assert_eq!(
        checks,
        vec![
            EventCheck::UnknownDevice,
            EventCheck::Valid,
            EventCheck::WrongTeam
        ]
    );
    assert_eq!(report.invalid_events, 2);
}

#[test]
fn bad_genesis_and_duplicates() {
    let team = Uuid::new_v4();
    let a = device();
    let mut log = chain(team, &a, 2);
    log[0].event.prev_hash = Fixed([1; 32]);
    sign_audit_event(&mut log[0].event, &a.keys);
    let mut twin = chain(team, &a, 2)[1].clone();
    twin.event.prev_hash = audit_event_hash(&log[0].event);
    sign_audit_event(&mut twin.event, &a.keys);
    log.insert(2, twin);
    let (_, report) = run(team, &log, &authors(&[&a]));
    assert!(
        report
            .problems
            .contains(&ChainProblem::BadGenesis { device_id: a.id })
    );
    assert!(report.problems.contains(&ChainProblem::Duplicate {
        device_id: a.id,
        seq: 1
    }));
}

#[test]
fn missing_first_events_are_reported() {
    // The whole log is checked, so a chain that doesn't start at 0 is a
    // deletion, not an unseen window.
    let team = Uuid::new_v4();
    let a = device();
    let log: Vec<_> = chain(team, &a, 5).into_iter().skip(2).collect();
    let (_, report) = run(team, &log, &authors(&[&a]));
    assert_eq!(
        report.problems,
        vec![ChainProblem::MissingStart {
            device_id: a.id,
            first_seq: 2
        }]
    );
    assert!(!report.chains[0].from_genesis());
    assert_eq!(
        (report.chains[0].first_seq, report.chains[0].last_seq),
        (2, 4)
    );
}

#[test]
fn events_out_of_chain_order_are_flagged_not_trusted() {
    let team = Uuid::new_v4();
    let (a, b) = (device(), device());
    let mut log = in_chain_order(
        chain(team, &a, 3)
            .into_iter()
            .chain(chain(team, &b, 2))
            .collect(),
    );
    // Newest first within the first device: seq goes backwards.
    let first_device = log[0].event.device_id;
    let n = log
        .iter()
        .filter(|r| r.event.device_id == first_device)
        .count();
    log[..n].reverse();
    let (_, report) = run(team, &log, &authors(&[&a, &b]));
    assert!(
        report
            .problems
            .iter()
            .any(|p| matches!(p, ChainProblem::OutOfOrder { .. }))
    );
    assert!(!report.is_clean());
}

#[test]
fn a_device_coming_back_after_its_turn_is_out_of_order() {
    let team = Uuid::new_v4();
    let (a, b) = (device(), device());
    let mut log = in_chain_order(
        chain(team, &a, 1)
            .into_iter()
            .chain(chain(team, &b, 1))
            .collect(),
    );
    let again = log[0].clone();
    log.push(again);
    let (_, report) = run(team, &log, &authors(&[&a, &b]));
    assert!(
        report
            .problems
            .iter()
            .any(|p| matches!(p, ChainProblem::OutOfOrder { .. }))
    );
}
