use super::testutil::*;
use super::*;
use crate::services::teams::{queue_edit, read_vault};
use bssh_teams_proto::api::AuditKind;
use bssh_teams_proto::layout::{AUDIT_GENESIS, audit_event_hash};

fn engine(f: &Fixture) -> SyncEngine<'_, FakeServer, FakeCodec> {
    SyncEngine::new(&f.store, &f.server, &f.me, f.team)
}

fn names(f: &Fixture) -> Vec<String> {
    let mut n: Vec<_> = read_vault(&f.store, &f.me, f.team)
        .unwrap()
        .connections
        .iter()
        .map(|c| c.record.name.clone())
        .collect();
    n.sort();
    n
}

#[tokio::test]
async fn initial_pull_with_pagination() {
    let f = fixture();
    for i in 0..5 {
        let e = f
            .other
            .seal(Uuid::new_v4(), 0, &conn(&format!("host{i}")))
            .unwrap();
        f.server.state.borrow_mut().put(e);
    }
    let report = engine(&f).with_page_size(2).sync().await;
    assert!(report.is_clean(), "{report:?}");
    assert_eq!(report.pulled, 5);
    assert_eq!(f.server.pull_calls.get(), 3, "2 + 2 + 1 entries");
    assert_eq!(f.store.last_pulled_revision(f.team).unwrap(), 5);
    assert_eq!(names(&f).len(), 5);

    // A second run pulls nothing.
    let again = engine(&f).sync().await;
    assert_eq!(again.pulled, 0);
}

#[tokio::test]
async fn highest_revision_per_entry_wins() {
    let f = fixture();
    let id = Uuid::new_v4();
    let v1 = f.other.seal(id, 0, &conn("old")).unwrap();
    let v2 = f.other.seal(id, 1, &conn("new")).unwrap();
    {
        let mut st = f.server.state.borrow_mut();
        st.put(v1);
        st.put(v2);
    }
    engine(&f).sync().await;
    assert_eq!(names(&f), vec!["new"]);
    assert_eq!(f.store.entries(f.team).unwrap().len(), 1);
}

#[tokio::test]
async fn local_edit_is_visible_immediately_and_pushed() {
    let f = fixture();
    let id = Uuid::new_v4();
    queue_edit(&f.store, &f.me, f.team, id, &conn("db1")).unwrap();
    // Local-first: readable before any sync, flagged as pending.
    let view = read_vault(&f.store, &f.me, f.team).unwrap();
    assert_eq!(view.connections.len(), 1);
    assert!(view.connections[0].pending);

    let report = engine(&f).sync().await;
    assert!(report.is_clean(), "{report:?}");
    assert_eq!(report.pushed, 1);
    assert!(f.store.outbox(f.team).unwrap().is_empty());
    let st = f.server.state.borrow();
    assert_eq!(st.history.len(), 1);
    assert_eq!(st.history[0].revision, 1);
    drop(st);
    let view = read_vault(&f.store, &f.me, f.team).unwrap();
    assert!(!view.connections[0].pending);
    assert_eq!(view.connections[0].revision, 1);
}

#[tokio::test]
async fn concurrent_edit_is_resealed_and_repushed() {
    let f = fixture();
    let id = Uuid::new_v4();
    queue_edit(&f.store, &f.me, f.team, id, &conn("shared-v1")).unwrap();
    engine(&f).sync().await;

    // Local edit based on revision 1 ...
    queue_edit(&f.store, &f.me, f.team, id, &conn("mine")).unwrap();
    // ... but someone else edits first, after our pull and before our push.
    let theirs = f.other.seal(id, 1, &conn("theirs")).unwrap();
    *f.server.before_push.borrow_mut() = Some(Box::new(move |st| {
        st.put(theirs);
    }));

    let report = engine(&f).sync().await;
    assert!(report.is_clean(), "{report:?}");
    assert_eq!(report.conflicts_resolved, 1);
    assert_eq!(report.pushed, 1);
    assert!(f.store.outbox(f.team).unwrap().is_empty());

    let st = f.server.state.borrow();
    assert_eq!(st.history.len(), 3, "their version stays in history");
    let last = st.history.last().unwrap();
    assert_eq!(last.base_revision, 2, "re-sealed on the new revision");
    assert_eq!(conn_name(&f.me.open(last).unwrap()), "mine");
    drop(st);
    assert_eq!(names(&f), vec!["mine"]);
}

#[tokio::test]
async fn remote_tombstone_drops_local_edit_and_reports_it() {
    let f = fixture();
    let id = Uuid::new_v4();
    queue_edit(&f.store, &f.me, f.team, id, &conn("doomed")).unwrap();
    engine(&f).sync().await;

    queue_edit(&f.store, &f.me, f.team, id, &conn("doomed-edited")).unwrap();
    let tomb = f.other.seal(id, 1, &VaultPayload::Tombstone).unwrap();
    f.server.state.borrow_mut().put(tomb);

    let report = engine(&f).sync().await;
    assert_eq!(report.dropped_edits.len(), 1, "{report:?}");
    assert_eq!(report.dropped_edits[0].entry_id, id);
    assert_eq!(report.pushed, 0);
    assert!(f.store.outbox(f.team).unwrap().is_empty());
    assert!(names(&f).is_empty());
    assert_eq!(f.server.state.borrow().history.len(), 2, "nothing pushed");
}

#[tokio::test]
async fn server_failure_mid_push_keeps_outbox_then_recovers() {
    let f = fixture();
    queue_edit(&f.store, &f.me, f.team, Uuid::new_v4(), &conn("a")).unwrap();
    queue_edit(&f.store, &f.me, f.team, Uuid::new_v4(), &conn("b")).unwrap();
    f.server.fail_pushes.set(1);

    let report = engine(&f).sync().await;
    assert!(!report.is_clean());
    assert_eq!(report.pushed, 0);
    assert_eq!(f.store.outbox(f.team).unwrap().len(), 2, "outbox intact");
    assert_eq!(names(&f), vec!["a", "b"], "still readable locally");

    let report = engine(&f).sync().await;
    assert!(report.is_clean(), "{report:?}");
    assert_eq!(report.pushed, 2);
    assert!(f.store.outbox(f.team).unwrap().is_empty());
    assert_eq!(f.server.state.borrow().history.len(), 2);
}

#[tokio::test]
async fn lost_push_response_does_not_duplicate_the_edit() {
    let f = fixture();
    let id = Uuid::new_v4();
    queue_edit(&f.store, &f.me, f.team, id, &conn("once")).unwrap();
    f.server.lose_next_push_response.set(true);

    let first = engine(&f).sync().await;
    assert!(!first.is_clean());
    assert_eq!(f.store.outbox(f.team).unwrap().len(), 1);
    assert_eq!(f.server.state.borrow().history.len(), 1, "server has it");

    let second = engine(&f).sync().await;
    assert!(second.is_clean(), "{second:?}");
    assert_eq!(second.pushed, 1);
    assert!(f.store.outbox(f.team).unwrap().is_empty());
    assert_eq!(f.server.state.borrow().history.len(), 1, "no duplicate");
}

#[tokio::test]
async fn audit_events_upload_in_order_and_duplicates_are_success() {
    let f = fixture();
    let id = Some(Uuid::new_v4());
    let mut events = Vec::new();
    for kind in [
        AuditKind::SessionStart,
        AuditKind::VaultRead,
        AuditKind::SessionEnd,
    ] {
        events.push(f.store.append_audit_event(f.team, &f.me, kind, id).unwrap());
    }
    // Hash chain: genesis, then each event hashes its predecessor.
    assert_eq!(events[0].prev_hash, AUDIT_GENESIS);
    assert_eq!(events[1].prev_hash, audit_event_hash(&events[0]));
    assert_eq!(events[2].prev_hash, audit_event_hash(&events[1]));
    assert_eq!(
        events.iter().map(|e| e.seq).collect::<Vec<_>>(),
        vec![0, 1, 2]
    );

    // The server already stored event 0 (an earlier response was lost).
    {
        let mut st = f.server.state.borrow_mut();
        st.audit_seen.insert(events[0].event_id);
        st.next_audit_seq = 1;
        st.audit_stored.push(events[0].clone());
    }
    let report = engine(&f).sync().await;
    assert!(report.is_clean(), "{report:?}");
    assert_eq!(report.audit_uploaded, 3);
    assert!(
        f.store
            .pending_audit(f.team, f.me.device, 10)
            .unwrap()
            .is_empty()
    );
    let st = f.server.state.borrow();
    assert_eq!(
        st.audit_stored.iter().map(|e| e.seq).collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    drop(st);

    // The chain continues across uploads.
    let next = f
        .store
        .append_audit_event(f.team, &f.me, AuditKind::VaultWrite, None)
        .unwrap();
    assert_eq!(next.seq, 3);
    assert_eq!(next.prev_hash, audit_event_hash(&events[2]));
}

#[tokio::test]
async fn audit_chain_error_keeps_events_queued() {
    let f = fixture();
    f.store
        .append_audit_event(f.team, &f.me, AuditKind::SessionStart, None)
        .unwrap();
    f.server.state.borrow_mut().next_audit_seq = 7; // server expects another seq
    let report = engine(&f).sync().await;
    assert!(!report.is_clean());
    assert_eq!(
        f.store
            .pending_audit(f.team, f.me.device, 10)
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn full_audit_quota_keeps_events_queued_and_is_reported_once() {
    let f = fixture();
    for _ in 0..3 {
        f.store
            .append_audit_event(f.team, &f.me, AuditKind::SessionStart, None)
            .unwrap();
    }
    queue_edit(&f.store, &f.me, f.team, Uuid::new_v4(), &conn("a")).unwrap();
    f.server.state.borrow_mut().audit_quota_full = true;

    let report = engine(&f).sync().await;
    assert!(report.audit_quota_exceeded, "{report:?}");
    assert!(report.errors.is_empty(), "not an error line: {report:?}");
    assert!(!report.is_clean());
    assert_eq!(report.audit_uploaded, 0);
    assert_eq!(report.pushed, 1, "the vault still syncs");
    assert_eq!(f.server.audit_calls.get(), 1, "no retry within a sync");
    assert_eq!(
        f.store
            .pending_audit(f.team, f.me.device, 10)
            .unwrap()
            .len(),
        3,
        "nothing acknowledged, nothing dropped"
    );

    // The operator raises the limit: the same events go up, in order.
    f.server.state.borrow_mut().audit_quota_full = false;
    let report = engine(&f).sync().await;
    assert!(report.is_clean(), "{report:?}");
    assert_eq!(report.audit_uploaded, 3);
    assert!(
        f.store
            .pending_audit(f.team, f.me.device, 10)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn rotation_required_is_surfaced_and_edits_stay_queued() {
    let f = fixture();
    queue_edit(&f.store, &f.me, f.team, Uuid::new_v4(), &conn("a")).unwrap();
    f.server.state.borrow_mut().rotation_required = true;

    let report = engine(&f).sync().await;
    assert!(report.rotation_required);
    assert_eq!(report.pushed, 0);
    assert_eq!(f.store.outbox(f.team).unwrap().len(), 1);
    assert_eq!(f.server.push_calls.get(), 1, "stops after the refusal");

    // Once an admin rotates, the same edit goes through.
    f.server.state.borrow_mut().rotation_required = false;
    let report = engine(&f).sync().await;
    assert!(report.is_clean(), "{report:?}");
    assert_eq!(report.pushed, 1);
}

#[tokio::test]
async fn relabeled_old_entry_is_rejected() {
    let f = fixture();
    let id = Uuid::new_v4();
    let v1 = f.other.seal(id, 0, &conn("v1")).unwrap();
    let v2 = f.other.seal(id, 1, &conn("v2")).unwrap();
    {
        let mut st = f.server.state.borrow_mut();
        st.put(v1.clone());
        st.put(v2);
    }
    engine(&f).sync().await;
    assert_eq!(names(&f), vec!["v2"]);

    // The server replays the old ciphertext under a newer revision label.
    f.server.state.borrow_mut().put_at(v1, 3);
    let report = engine(&f).sync().await;
    assert_eq!(report.rejected.len(), 1, "{report:?}");
    assert_eq!(report.rejected[0].entry_id, id);
    assert!(!report.is_clean());
    assert_eq!(report.pulled, 0);
    assert_eq!(names(&f), vec!["v2"], "local copy untouched");
    assert_eq!(f.store.entry(f.team, id).unwrap().unwrap().revision, 2);
    assert_eq!(f.store.last_pulled_revision(f.team).unwrap(), 3);
}

#[tokio::test]
async fn skipped_revision_is_rejected_but_valid_entries_still_apply() {
    let f = fixture();
    let id = Uuid::new_v4();
    let other_id = Uuid::new_v4();
    f.server
        .state
        .borrow_mut()
        .put(f.other.seal(id, 0, &conn("a1")).unwrap());
    engine(&f).sync().await;

    // Revision 2 of `id` is hidden: the next edit is based on 2, not 1.
    let skipped = f.other.seal(id, 2, &conn("a3")).unwrap();
    let fine = f.other.seal(other_id, 0, &conn("b")).unwrap();
    {
        let mut st = f.server.state.borrow_mut();
        st.put_at(skipped, 3);
        st.put_at(fine, 4);
    }
    let report = engine(&f).sync().await;
    assert_eq!(report.rejected.len(), 1, "{report:?}");
    assert_eq!(report.rejected[0].revision, 3);
    assert_eq!(report.pulled, 1);
    assert_eq!(names(&f), vec!["a1", "b"]);
}

#[tokio::test]
async fn unknown_author_is_rejected() {
    let f = fixture();
    *f.me.known.borrow_mut() = Some([f.me.device].into_iter().collect());
    let id = Uuid::new_v4();
    f.server
        .state
        .borrow_mut()
        .put(f.other.seal(id, 0, &conn("evil")).unwrap());
    let report = engine(&f).sync().await;
    assert_eq!(report.rejected.len(), 1, "{report:?}");
    assert!(report.rejected[0].reason.contains("unknown author"));
    assert!(f.store.entry(f.team, id).unwrap().is_none());
    assert!(names(&f).is_empty());
}

#[tokio::test]
async fn own_accepted_push_is_not_flagged_when_pulled_back() {
    let f = fixture();
    queue_edit(&f.store, &f.me, f.team, Uuid::new_v4(), &conn("mine")).unwrap();
    let first = engine(&f).sync().await;
    assert!(first.is_clean(), "{first:?}");
    // Cursor was still 0 after the push, so the next pull re-delivers it.
    let second = engine(&f).sync().await;
    assert!(second.is_clean(), "{second:?}");
    assert_eq!(second.pulled, 0);
}
