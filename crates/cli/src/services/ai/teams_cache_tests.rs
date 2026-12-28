use super::*;
use std::sync::atomic::Ordering;

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn end_event(run: &str) -> AiEvent {
    AiEvent::RunEnded {
        run_id: run.into(),
        reason: "done".into(),
    }
}

#[test]
fn non_teams_forwarding_short_circuits_without_reopening_db() {
    let _guard = TEST_LOCK.lock().unwrap();
    clear_cache();

    let dir = tempfile::tempdir().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("t.db"),
        ..Default::default()
    };

    // Missing DB file: zero opens.
    let before = DB_OPEN_COUNT.load(Ordering::Relaxed);
    forward_event(&config, &end_event("r0")).unwrap();
    assert_eq!(DB_OPEN_COUNT.load(Ordering::Relaxed), before);
    assert!(!config.database_path.exists());

    // Create a normal non-Teams DB.
    let _db = Database::new(&config).unwrap();

    // First event probes the DB once and caches Disabled.
    forward_event(&config, &end_event("r1")).unwrap();
    assert_eq!(DB_OPEN_COUNT.load(Ordering::Relaxed), before + 1);

    // Subsequent events do NOT reopen SQLite at all.
    for i in 0..10 {
        forward_event(&config, &end_event(&format!("r-{i}"))).unwrap();
    }
    assert_eq!(DB_OPEN_COUNT.load(Ordering::Relaxed), before + 1);
}

#[test]
fn detects_teams_identity_added_after_disabled_and_reuses_connection() {
    let _guard = TEST_LOCK.lock().unwrap();
    clear_cache();

    let dir = tempfile::tempdir().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("teams.db"),
        ..Default::default()
    };
    let db = Database::new(&config).unwrap();

    // Initially outside Teams -> cached Disabled.
    let before = DB_OPEN_COUNT.load(Ordering::Relaxed);
    forward_event(&config, &end_event("r0")).unwrap();
    assert_eq!(DB_OPEN_COUNT.load(Ordering::Relaxed), before + 1);

    // Now configure Teams identity in the DB (bumps SQLite change counter).
    db.conn
        .execute(
            "INSERT INTO teams_identity (id, server_url, email, account_id, device_id, created_at)
             VALUES (1, 'https://t.example', 'a@b.io', ?1, ?2, ?3)",
            params![
                Uuid::new_v4().to_string(),
                Uuid::new_v4().to_string(),
                Utc::now().to_rfc3339()
            ],
        )
        .unwrap();

    // First event after enabling Teams detects the change and opens Active connection.
    forward_event(&config, &end_event("r1")).unwrap();
    assert_eq!(DB_OPEN_COUNT.load(Ordering::Relaxed), before + 2);

    // Subsequent events reuse the open connection without reopening Database::new!
    forward_event(&config, &end_event("r2")).unwrap();
    forward_event(&config, &end_event("r3")).unwrap();
    assert_eq!(DB_OPEN_COUNT.load(Ordering::Relaxed), before + 2);

    // Verify ai_audit_runs recorded the runs.
    let count: i64 = db
        .conn
        .query_row("SELECT count(*) FROM ai_audit_runs", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 3);
}
