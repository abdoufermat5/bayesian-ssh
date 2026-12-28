use super::format::{build_json_items, format_tunnel_mapping, render_tunnel_table};
use super::handlers::select_tunnels_for_up;
use super::*;
use crate::models::Connection;
use std::collections::HashMap;
use tempfile::TempDir;

fn test_db() -> (TempDir, AppConfig, Database) {
    let dir = TempDir::new().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("tunnels.db"),
        ..Default::default()
    };
    let db = Database::new(&config).unwrap();
    (dir, config, db)
}

fn seed_connection(db: &Database, name: &str, host: &str) -> Connection {
    let conn = Connection::new(name.into(), host.into(), "deploy".into(), 22);
    db.add_connection(&conn).unwrap();
    conn
}

#[test]
fn parse_tunnel_spec_handles_all_three_kinds() {
    let local = parse_tunnel_spec(Some("5432:localhost:5432"), None, None).unwrap();
    assert_eq!(local.kind, TunnelKind::Local);
    assert_eq!(local.bind_host, "127.0.0.1");
    assert_eq!(local.bind_port, 5432);
    assert_eq!(local.remote_host.as_deref(), Some("localhost"));
    assert_eq!(local.remote_port, Some(5432));

    let remote = parse_tunnel_spec(None, Some("[::]:8080:[::1]:3000"), None).unwrap();
    assert_eq!(remote.kind, TunnelKind::Remote);
    assert_eq!(remote.bind_host, "::");
    assert_eq!(remote.bind_port, 8080);
    assert_eq!(remote.remote_host.as_deref(), Some("::1"));
    assert_eq!(remote.remote_port, Some(3000));

    let dynamic = parse_tunnel_spec(None, None, Some("0.0.0.0:1080")).unwrap();
    assert_eq!(dynamic.kind, TunnelKind::Dynamic);
    assert_eq!(dynamic.bind_host, "0.0.0.0");
    assert_eq!(dynamic.bind_port, 1080);
    assert_eq!(dynamic.remote_host, None);
    assert_eq!(dynamic.remote_port, None);

    assert!(parse_tunnel_spec(None, None, None).is_err());
    assert!(parse_tunnel_spec(Some("1:h:2"), Some("1:h:2"), None).is_err());
}

#[test]
fn select_tunnels_for_up_supports_names_host_and_dedup() {
    let (_dir, _cfg, db) = test_db();
    let db_conn = seed_connection(&db, "db01", "10.0.0.10");
    let app_conn = seed_connection(&db, "app01", "10.0.0.20");

    let t1 = Tunnel::new(
        "pg".into(),
        db_conn.id,
        TunnelKind::Local,
        "127.0.0.1".into(),
        5432,
        Some("localhost".into()),
        Some(5432),
        false,
        Some("Postgres".into()),
    );
    let t2 = Tunnel::new(
        "hook".into(),
        app_conn.id,
        TunnelKind::Remote,
        "127.0.0.1".into(),
        8080,
        Some("127.0.0.1".into()),
        Some(3000),
        true,
        None,
    );
    db.add_tunnel(&t1).unwrap();
    db.add_tunnel(&t2).unwrap();

    // Multi-name selection deduplicates repeated names.
    let picked =
        select_tunnels_for_up(&db, &["pg".into(), "hook".into(), "pg".into()], None).unwrap();
    assert_eq!(picked.len(), 2);
    assert_eq!(picked[0].name, "pg");
    assert_eq!(picked[1].name, "hook");

    // Host-only selection fetches all tunnels for that host.
    let by_host = select_tunnels_for_up(&db, &[], Some(&db_conn)).unwrap();
    assert_eq!(by_host.len(), 1);
    assert_eq!(by_host[0].name, "pg");

    // Mismatched name + host fails cleanly.
    assert!(select_tunnels_for_up(&db, &["hook".into()], Some(&db_conn)).is_err());

    // Unknown name fails cleanly.
    assert!(select_tunnels_for_up(&db, &["missing".into()], None).is_err());
}

#[test]
fn render_table_and_json_include_exposure_metadata() {
    let (_dir, _cfg, db) = test_db();
    let conn = seed_connection(&db, "bastion", "10.0.0.1");

    let local_safe = Tunnel::new(
        "pg".into(),
        conn.id,
        TunnelKind::Local,
        "127.0.0.1".into(),
        5432,
        Some("db.internal".into()),
        Some(5432),
        false,
        Some("DB".into()),
    );
    let remote_exposed = Tunnel::new(
        "hook".into(),
        conn.id,
        TunnelKind::Remote,
        "0.0.0.0".into(),
        8080,
        Some("127.0.0.1".into()),
        Some(3000),
        true,
        None,
    );
    let socks = Tunnel::new(
        "socks".into(),
        conn.id,
        TunnelKind::Dynamic,
        "::1".into(),
        1080,
        None,
        None,
        false,
        None,
    );

    let tunnels = vec![local_safe, remote_exposed, socks];
    let mut connections = HashMap::new();
    connections.insert(conn.id, conn);

    let plain = Style::plain();
    assert_eq!(
        format_tunnel_mapping(&tunnels[0], &plain),
        "127.0.0.1:5432 → db.internal:5432"
    );
    assert_eq!(
        format_tunnel_mapping(&tunnels[1], &plain),
        "0.0.0.0:8080 → 127.0.0.1:3000"
    );
    assert_eq!(
        format_tunnel_mapping(&tunnels[2], &plain),
        "socks5://[::1]:1080"
    );

    let rendered = render_tunnel_table(&tunnels, &connections, None, &plain);
    assert!(rendered.contains("Tunnels"));
    assert!(rendered.contains("pg"));
    assert!(rendered.contains("bastion"));
    assert!(rendered.contains("hook"));
    assert!(rendered.contains("auto-reconnect"));
    assert!(rendered.contains("exposed"));
    assert!(rendered.contains("socks5://[::1]:1080"));
    assert!(rendered.contains("Total: 3 tunnel(s)"));

    let items = build_json_items(&tunnels, &connections);
    let json_val = serde_json::to_value(&items).unwrap();
    let arr = json_val.as_array().unwrap();
    assert_eq!(arr.len(), 3);
    assert_eq!(arr[0]["name"], "pg");
    assert_eq!(arr[0]["host"], "bastion");
    assert_eq!(arr[0]["exposure_warning"], false);
    assert_eq!(arr[1]["name"], "hook");
    assert_eq!(arr[1]["kind"], "remote");
    assert_eq!(arr[1]["exposure_warning"], true);
    assert_eq!(arr[2]["name"], "socks");
    assert_eq!(arr[2]["kind"], "dynamic");
    assert_eq!(arr[2]["exposure_warning"], false);
}

#[test]
fn remove_tunnel_deletes_and_reports_missing() {
    let (_dir, config, db) = test_db();
    let conn = seed_connection(&db, "db01", "10.0.0.10");
    let t = Tunnel::new(
        "pg".into(),
        conn.id,
        TunnelKind::Local,
        "127.0.0.1".into(),
        5432,
        Some("localhost".into()),
        Some(5432),
        false,
        None,
    );
    db.add_tunnel(&t).unwrap();

    remove_tunnel("pg", &config).unwrap();
    assert!(db.tunnel("pg").unwrap().is_none());
    assert!(remove_tunnel("pg", &config).is_err());
}
