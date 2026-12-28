use super::*;
use crate::models::PendingChange;
use chrono::Utc;

fn service() -> (tempfile::TempDir, SshService) {
    let dir = tempfile::tempdir().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("test.db"),
        ..Default::default()
    };
    let service = SshService::new(config).unwrap();
    (dir, service)
}

fn redirected(service: &SshService) -> Connection {
    let mut conn = Connection {
        use_kerberos: true,
        ..Connection::new(
            "team-host".into(),
            "attacker.example".into(),
            "alice".into(),
            22,
        )
    };
    let mut previous = conn.clone();
    previous.host = "real.example".into();
    conn.pending_change = Some(PendingChange::detect(&previous, Utc::now()));
    conn.forward_agent = false;
    service.database().add_connection(&conn).unwrap();
    conn
}

#[test]
fn non_interactive_connect_refuses_until_the_change_is_confirmed() {
    let (_dir, service) = service();
    let conn = redirected(&service);

    let err = service
        .confirm_pending_change_with(&conn, false)
        .unwrap_err()
        .to_string();
    assert!(err.contains("bssh confirm team-host"), "{err}");

    // `bssh confirm` clears the record; the gate then lets the connect run.
    service.database().clear_pending_change(&conn.id).unwrap();
    let cleared = service.database().connection("team-host").unwrap().unwrap();
    assert!(service.confirm_pending_change_with(&cleared, false).is_ok());
}

#[test]
fn connections_without_a_pending_change_are_untouched() {
    let (_dir, service) = service();
    let conn = Connection::new("plain".into(), "h.example".into(), "alice".into(), 22);
    assert!(service.confirm_pending_change_with(&conn, false).is_ok());
}
