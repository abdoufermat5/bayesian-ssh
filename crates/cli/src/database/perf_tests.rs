//! Tests for the session lookups and the index-backed / batched query paths.

use super::session::{live_pid, next_prefix_bound};
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::{Connection, Session, Source, SourceKind};
use tempfile::{TempDir, tempdir};
use uuid::Uuid;

fn test_db() -> (Database, TempDir) {
    let dir = tempdir().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("test.db"),
        ..Default::default()
    };
    (Database::new(&config).unwrap(), dir)
}

fn conn(name: &str) -> Connection {
    Connection::new(name.into(), format!("{name}.example"), "ops".into(), 22)
}

/// `EXPLAIN QUERY PLAN` details for `sql`, joined.
fn plan(db: &Database, sql: &str) -> String {
    let mut stmt = db
        .conn
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .unwrap();
    let rows = stmt.query_map([], |r| r.get::<_, String>(3)).unwrap();
    rows.map(Result::unwrap).collect::<Vec<_>>().join(" | ")
}

fn add_recorded_session(db: &Database, connection: &Connection, id: &str) -> Uuid {
    let mut session = Session::new(connection.clone());
    session.id = Uuid::parse_str(id).unwrap();
    session.recording_path = Some(format!("/tmp/{id}.cast"));
    session.mark_terminated(0);
    db.add_session(&session).unwrap();
    session.id
}

#[test]
fn live_pid_rejects_dangerous_values() {
    assert!(live_pid(0).is_none());
    assert!(live_pid(1).is_none());
    assert!(live_pid(u32::MAX).is_none());
    assert!(live_pid(i32::MAX as u32 + 1).is_none());
    assert!(live_pid(std::process::id()).is_some());
}

#[test]
fn recording_search_session_text_handles_fts_syntax_and_finds_phrase() {
    let (db, _dir) = test_db();
    let conn = Connection::new(
        "web-prod".into(),
        "web.example.com".into(),
        "deploy".into(),
        22,
    );
    db.add_connection(&conn).unwrap();

    let mut session = Session::new(conn);
    session.recording_path = Some("/tmp/fake.cast".into());
    session.mark_terminated(0);
    db.add_session(&session).unwrap();

    db.index_session_text(
        session.id,
        "deploy@web:~$ sudo systemctl restart nginx\nnginx: configuration file ok\n",
    )
    .unwrap();

    for hostile in [
        "\"",
        "*",
        "OR",
        "NEAR(",
        "\" * OR NEAR( systemctl",
        "NEAR(foo, bar) OR * \"unclosed",
    ] {
        let res = db.search_session_text(hostile, None, None, 10);
        assert!(res.is_ok(), "failed on query {hostile:?}: {res:?}");
    }

    let hits = db
        .search_session_text("systemctl restart nginx", None, None, 10)
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].session_id, session.id.to_string());
    assert_eq!(hits[0].connection_name, "web-prod");
    assert!(hits[0].snippet.contains("[systemctl]") || hits[0].snippet.contains("systemctl"));
}

#[test]
fn recording_path_resolves_exact_ids_prefixes_and_ambiguity() {
    let (db, _dir) = test_db();
    let c = conn("rec");
    db.add_connection(&c).unwrap();
    let a = add_recorded_session(&db, &c, "abcdef01-0000-4000-8000-000000000001");
    add_recorded_session(&db, &c, "abcdef01-0000-4000-8000-000000000002");
    let b = add_recorded_session(&db, &c, "fedcba98-0000-4000-8000-000000000003");

    let exact = db.recording_path(&a.to_string()).unwrap().unwrap();
    assert_eq!(exact, (a, format!("/tmp/{a}.cast")));
    // Prefixes are matched case-insensitively, like the old LIKE query.
    assert_eq!(
        db.recording_path("FEDCBA").unwrap().map(|(id, _)| id),
        Some(b)
    );
    assert!(db.recording_path("123456").unwrap().is_none());
    let err = db.recording_path("abcdef01").unwrap_err().to_string();
    assert!(err.contains("ambiguous"), "{err}");
    assert!(
        db.recording_path("abc").is_err(),
        "prefixes under 6 chars are refused"
    );
}

#[test]
fn prefix_bound_is_the_next_string_after_every_extension() {
    assert_eq!(next_prefix_bound("abc").as_deref(), Some("abd"));
    assert_eq!(next_prefix_bound("a9").as_deref(), Some("a:"));
    assert_eq!(next_prefix_bound("a\u{d7ff}").as_deref(), Some("a\u{e000}"));
    assert_eq!(next_prefix_bound("a\u{10ffff}").as_deref(), Some("b"));
    assert_eq!(next_prefix_bound(""), None);
}

#[test]
fn source_and_session_lookups_use_their_indexes() {
    let (db, _dir) = test_db();
    let by_source = plan(
        &db,
        "SELECT id FROM connections WHERE source_id = 'x' AND source_id IS NOT NULL",
    );
    assert!(
        by_source.contains("idx_connections_source_external"),
        "{by_source}"
    );
    let by_prefix = plan(
        &db,
        "SELECT id, recording_path FROM sessions WHERE id >= 'abc' AND id < 'abd'",
    );
    assert!(by_prefix.contains("SEARCH sessions"), "{by_prefix}");
}

#[test]
fn batch_insert_skips_existing_names_and_reports_invalid_rows() {
    let (db, _dir) = test_db();
    db.add_connection(&conn("web")).unwrap();

    let mut tagged = conn("db");
    tagged.add_tag("Prod".into());
    let same_name_in_batch = Connection::new("db".into(), "other".into(), "ops".into(), 22);
    let existing_name = Connection::new("web".into(), "other".into(), "ops".into(), 22);
    let invalid = Connection::new("bad".into(), "h".into(), "-oProxyCommand=x".into(), 22);

    let res = db
        .add_connections_batch(&[tagged, same_name_in_batch, existing_name, invalid])
        .unwrap();
    assert_eq!((res.inserted, res.skipped), (1, 2));
    assert_eq!(res.errors.len(), 1);
    assert_eq!(res.errors[0].0, "bad");

    assert_eq!(db.connection("db").unwrap().unwrap().host, "db.example");
    assert_eq!(db.connection("web").unwrap().unwrap().host, "web.example");
    assert!(db.connection("bad").unwrap().is_none());
    let prod = Connection::normalize_tag("Prod").unwrap();
    assert_eq!(db.tag_counts().unwrap().get(&prod), Some(&1));
}

#[test]
fn names_outside_a_source_include_unsourced_and_other_sources() {
    let (db, _dir) = test_db();
    let ours = Source::new("ours".into(), SourceKind::SshConfig, serde_json::json!({}));
    let theirs = Source::new("theirs".into(), SourceKind::Ansible, serde_json::json!({}));
    db.add_source(&ours).unwrap();
    db.add_source(&theirs).unwrap();

    let mut a = conn("from-ours");
    a.source_id = Some(ours.id);
    let mut b = conn("from-theirs");
    b.source_id = Some(theirs.id);
    for c in [a, b, conn("manual")] {
        db.add_connection(&c).unwrap();
    }

    let mut names: Vec<String> = db
        .connection_names_not_in_source(ours.id)
        .unwrap()
        .into_iter()
        .collect();
    names.sort();
    assert_eq!(names, ["from-theirs", "manual"]);
}
