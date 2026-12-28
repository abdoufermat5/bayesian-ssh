use super::{open, sample};
use crate::database::escape_like;
use crate::models::Connection;
use tempfile::tempdir;

#[test]
fn escape_like_doubles_wildcards() {
    assert_eq!(escape_like("foo%bar"), "foo\\%bar");
    assert_eq!(escape_like("a_b"), "a\\_b");
    assert_eq!(escape_like("a\\b"), "a\\\\b");
    assert_eq!(escape_like("plain"), "plain");
}

#[test]
fn close_stale_sessions_ends_only_sessions_whose_process_is_gone() {
    use crate::models::{Session, SessionStatus};

    let dir = tempdir().unwrap();
    let db = open(dir.path());
    let conn = sample("web");
    db.add_connection(&conn).unwrap();

    // A pid that existed and has been reaped, so it is no longer alive.
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let dead_pid = child.id();
    child.wait().unwrap();

    let mut live = Session::new(conn.clone());
    live.mark_active(std::process::id());
    db.add_session(&live).unwrap();
    let mut dead = Session::new(conn.clone());
    dead.mark_active(dead_pid);
    db.add_session(&dead).unwrap();
    let mut finished = Session::new(conn);
    finished.mark_terminated(0);
    db.add_session(&finished).unwrap();

    let closed = db.close_stale_sessions().unwrap();
    assert_eq!(closed, vec![("web".to_string(), Some(dead_pid))]);

    let history = db.session_history(None, 10, None, false).unwrap();
    let open: Vec<_> = history.iter().filter(|e| e.ended_at.is_none()).collect();
    assert_eq!(open.len(), 1, "only the live session stays open");
    assert!(matches!(open[0].status, SessionStatus::Active));
    // Unknown exit: the reconciled session must not be reported as failed.
    assert!(
        history
            .iter()
            .all(|e| e.ended_at.is_none() || e.exit_code.is_none_or(|c| c == 0))
    );
}

#[test]
fn removed_tags_do_not_resurrect_after_reopen() {
    let dir = tempdir().unwrap();
    let mut conn = sample("web");
    conn.add_tag("prod".into());
    {
        let db = open(dir.path());
        db.add_connection(&conn).unwrap();
        conn.remove_tag("prod");
        db.update_connection(&conn).unwrap();
        let got = db.connection("web").unwrap().unwrap();
        assert!(got.tags.is_empty(), "stale tags returned: {:?}", got.tags);
    }
    let db = open(dir.path());
    let got = db.connection("web").unwrap().unwrap();
    assert!(got.tags.is_empty(), "tags resurrected: {:?}", got.tags);
}

#[test]
fn remove_connection_deletes_aliases_and_tags() {
    let dir = tempdir().unwrap();
    let db = open(dir.path());
    let mut conn = sample("web");
    conn.add_tag("prod".into());
    db.add_connection(&conn).unwrap();
    db.add_alias("w", &conn.id.to_string()).unwrap();

    assert!(db.remove_connection("web").unwrap());
    assert!(db.tag_counts().unwrap().is_empty());
    assert!(db.connection_by_alias("w").unwrap().is_none());
    let aliases: i64 = db
        .conn
        .query_row("SELECT COUNT(*) FROM aliases", [], |r| r.get(0))
        .unwrap();
    assert_eq!(aliases, 0);
}

#[test]

fn clearing_a_pending_change_leaves_the_route_alone() {
    let dir = tempdir().unwrap();
    let db = open(dir.path());
    let mut conn = sample("web");
    conn.pending_change = Some(crate::models::PendingChange::detect(
        &sample("web"),
        chrono::Utc::now(),
    ));
    db.add_connection(&conn).unwrap();
    assert!(
        db.connection("web")
            .unwrap()
            .unwrap()
            .pending_change
            .is_some()
    );

    db.clear_pending_change(&conn.id).unwrap();
    let stored = db.connection("web").unwrap().unwrap();
    assert!(stored.pending_change.is_none());
    assert_eq!(stored.host, "h.example.com");
}

#[test]
fn direct_connection_sessions_are_recorded() {
    use crate::models::Session;

    let dir = tempdir().unwrap();
    let db = open(dir.path());
    db.add_connection(&sample("web")).unwrap();
    // Never saved: `bssh connect deploy@10.0.0.9`.
    let mut direct = Connection::new("10.0.0.9".into(), "10.0.0.9".into(), "deploy".into(), 2222);
    direct.update_last_used();
    let mut session = Session::new(direct);
    session.mark_terminated(0);
    db.add_session(&session).unwrap();
    db.update_session(&session).unwrap();

    let history = db.session_history(None, 10, None, false).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].connection_name, "deploy@10.0.0.9:2222");
    let filtered = db
        .session_history(Some("10.0.0.9"), 10, None, false)
        .unwrap();
    assert_eq!(filtered.len(), 1, "the target is searchable");
    let linked: Option<String> = db
        .conn
        .query_row("SELECT connection_id FROM sessions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(linked, None);
}

#[test]
fn removing_a_host_keeps_its_sessions() {
    use crate::models::Session;

    let dir = tempdir().unwrap();
    let db = open(dir.path());
    let conn = sample("web");
    db.add_connection(&conn).unwrap();
    let mut session = Session::new(conn);
    session.mark_terminated(0);
    db.add_session(&session).unwrap();

    assert!(db.remove_connection("web").unwrap());
    let history = db.session_history(None, 10, None, false).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].connection_name, "u@h.example.com:22");
}
