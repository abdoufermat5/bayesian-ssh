use super::*;
use crate::services::ai::types::{ApprovalSubject, Scope, Tier};

fn run(id: &str) -> RunRecord {
    RunRecord {
        id: id.into(),
        client: "claude-code 1.0".into(),
        on_behalf_of: "alice".into(),
        policy: "default".into(),
        started: Utc::now().to_rfc3339(),
        ended: None,
        reason: None,
    }
}

fn request(id: &str, run_id: &str) -> ApprovalRequest {
    ApprovalRequest {
        request_id: id.into(),
        run_id: run_id.into(),
        client: "c".into(),
        tier: Tier::OutOfBand,
        subject: ApprovalSubject::Access {
            scope: Scope::default(),
            reason: "why".into(),
            duration: "30m".into(),
        },
        created_at: Utc::now().to_rfc3339(),
        expires_at: (Utc::now() + chrono::Duration::minutes(5)).to_rfc3339(),
        reason: String::new(),
    }
}

fn grant(id: &str, run_id: Option<&str>, mins: i64) -> Grant {
    Grant {
        grant_id: id.into(),
        run_id: run_id.map(String::from),
        tool: ToolName::Service,
        hosts: "web-*".into(),
        target: Some("nginx".into()),
        expires_at: (Utc::now() + chrono::Duration::minutes(mins)).to_rfc3339(),
    }
}

#[test]
fn open_creates_db_with_private_modes() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("ai");
    let store = AiStore::open_in(&dir).unwrap();
    assert!(store.path().exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let f = std::fs::metadata(store.path())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let d = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(f, 0o600);
        assert_eq!(d, 0o700);
    }
}

#[test]
fn two_handles_share_data() {
    let tmp = tempfile::tempdir().unwrap();
    let a = AiStore::open_in(tmp.path()).unwrap();
    let b = AiStore::open_in(tmp.path()).unwrap();
    a.start_run(&run("r1")).unwrap();
    assert!(b.run("r1").unwrap().is_some());
}

#[test]
fn run_lifecycle() {
    let tmp = tempfile::tempdir().unwrap();
    let s = AiStore::open_in(tmp.path()).unwrap();
    s.start_run(&run("r1")).unwrap();
    assert!(s.start_run(&run("r1")).is_err());
    assert_eq!(s.list_runs(true, 10).unwrap().len(), 1);
    s.end_run("r1", "done").unwrap();
    s.end_run("r1", "again").unwrap();
    let r = s.run("r1").unwrap().unwrap();
    assert_eq!(r.reason.as_deref(), Some("done"));
    assert!(r.ended.is_some());
    assert!(s.list_runs(true, 10).unwrap().is_empty());
    assert_eq!(s.list_runs(false, 10).unwrap().len(), 1);
    assert!(s.run("nope").unwrap().is_none());
}

#[test]
fn approval_lifecycle() {
    let tmp = tempfile::tempdir().unwrap();
    let s = AiStore::open_in(tmp.path()).unwrap();
    s.insert_request(&request("q1", "r1")).unwrap();
    s.insert_request(&request("q2", "r2")).unwrap();
    assert_eq!(s.pending_requests(None).unwrap().len(), 2);
    assert_eq!(s.pending_requests(Some("r1")).unwrap().len(), 1);
    assert_eq!(s.request_status("q1").unwrap().as_deref(), Some("pending"));
    let out = ApprovalOutcome::Denied {
        by: "alice".into(),
        reason: Some("no".into()),
    };
    s.record_outcome("q1", &out).unwrap();
    assert_eq!(s.request_status("q1").unwrap().as_deref(), Some("denied"));
    assert_eq!(s.outcome("q1").unwrap(), Some(out));
    assert_eq!(s.pending_requests(None).unwrap().len(), 1);
    assert_eq!(s.expire_pending("r2").unwrap(), 1);
    assert_eq!(s.outcome("q2").unwrap(), Some(ApprovalOutcome::Expired));
    assert!(s.request_status("zz").unwrap().is_none());
}

#[test]
fn pending_request_round_trips() {
    let tmp = tempfile::tempdir().unwrap();
    let s = AiStore::open_in(tmp.path()).unwrap();
    let r = request("q1", "r1");
    s.insert_request(&r).unwrap();
    assert_eq!(s.pending_requests(None).unwrap(), vec![r]);
}

#[test]
fn grants_expire_and_revoke() {
    let tmp = tempfile::tempdir().unwrap();
    let s = AiStore::open_in(tmp.path()).unwrap();
    s.add_grant(&grant("g1", Some("r1"), 10)).unwrap();
    s.add_grant(&grant("g2", None, 10)).unwrap();
    s.add_grant(&grant("g3", Some("r2"), 10)).unwrap();
    s.add_grant(&grant("gold", Some("r1"), -10)).unwrap();
    let ids: Vec<_> = s
        .active_grants(Some("r1"))
        .unwrap()
        .into_iter()
        .map(|g| g.grant_id)
        .collect();
    assert_eq!(ids, vec!["g1", "g2"]);
    assert_eq!(s.active_grants(None).unwrap().len(), 3);
    assert!(s.revoke_grant("g1").unwrap());
    assert!(!s.revoke_grant("g1").unwrap());
    assert!(!s.revoke_grant("missing").unwrap());
    assert_eq!(s.active_grants(Some("r1")).unwrap().len(), 1);
    assert!(
        s.add_grant(&Grant {
            grant_id: String::new(),
            ..grant("x", None, 1)
        })
        .is_err()
    );
}

#[test]
fn counters_window_and_run_isolation() {
    let tmp = tempfile::tempdir().unwrap();
    let s = AiStore::open_in(tmp.path()).unwrap();
    for _ in 0..3 {
        s.note("r1", CounterKind::Call).unwrap();
    }
    s.note("r2", CounterKind::Call).unwrap();
    s.note("r1", CounterKind::Denial).unwrap();
    let min = Duration::from_secs(60);
    assert_eq!(s.count_within("r1", CounterKind::Call, min).unwrap(), 3);
    assert_eq!(s.count_within("r2", CounterKind::Call, min).unwrap(), 1);
    assert_eq!(s.count_within("r1", CounterKind::Denial, min).unwrap(), 1);
    // Old events fall out of a short window.
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(
        s.count_within("r1", CounterKind::Call, Duration::from_millis(5))
            .unwrap(),
        0
    );
}

#[test]
fn changes_are_counted_per_run() {
    let tmp = tempfile::tempdir().unwrap();
    let s = AiStore::open_in(tmp.path()).unwrap();
    s.note_change("r1", "restart nginx").unwrap();
    s.note_change("r1", "edit /etc/x").unwrap();
    s.note_change("r2", "x").unwrap();
    assert_eq!(s.changes_in_run("r1").unwrap(), 2);
    assert_eq!(s.changes_in_run("r3").unwrap(), 0);
}

#[test]
fn concurrent_writers_do_not_lose_rows() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let handles: Vec<_> = (0..4)
        .map(|i| {
            let dir = dir.clone();
            std::thread::spawn(move || {
                let s = AiStore::open_in(&dir).unwrap();
                for _ in 0..25 {
                    s.note(&format!("r{i}"), CounterKind::Call).unwrap();
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    let s = AiStore::open_in(&dir).unwrap();
    for i in 0..4 {
        assert_eq!(
            s.count_within(
                &format!("r{i}"),
                CounterKind::Call,
                Duration::from_secs(3600)
            )
            .unwrap(),
            25
        );
    }
}
