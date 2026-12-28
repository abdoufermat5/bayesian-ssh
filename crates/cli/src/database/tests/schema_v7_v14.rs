use super::{open, sample};
use crate::config::AppConfig;
use crate::database::{Database, SCHEMA_VERSION};
use tempfile::tempdir;

#[test]
fn newer_schema_is_rejected() {
    let dir = tempdir().unwrap();
    {
        let db = open(dir.path());
        db.set_schema_version(SCHEMA_VERSION + 1).unwrap();
    }
    let config = AppConfig {
        database_path: dir.path().join("test.db"),
        ..Default::default()
    };
    assert!(Database::new(&config).is_err());
}

#[test]
fn v7_database_upgrades_with_teams_tables() {
    let dir = tempdir().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("test.db"),
        ..Default::default()
    };
    // Build a genuine v7 database by running migrations 1..=7 only.
    {
        let db = Database::open(&config).unwrap();
        db.migrate_v1_create_core_tables().unwrap();
        db.set_schema_version(1).unwrap();
        db.migrate_v2_add_sessions_transport().unwrap();
        db.set_schema_version(2).unwrap();
        db.migrate_v3_create_tags_and_status().unwrap();
        db.set_schema_version(3).unwrap();
        db.migrate_v4_purge_orphans().unwrap();
        db.set_schema_version(4).unwrap();
        db.migrate_v5_session_recordings().unwrap();
        db.set_schema_version(5).unwrap();
        db.migrate_v6_session_context().unwrap();
        db.set_schema_version(6).unwrap();
        db.migrate_v7_inventory_sources().unwrap();
        db.set_schema_version(7).unwrap();
        assert_eq!(db.current_schema_version().unwrap(), 7);
        let teams: i64 = db
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name = 'teams_local'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(teams, 0, "v7 has no teams tables");
        // Raw insert: `add_connection` writes columns v7 does not have yet.
        db.conn
            .execute(
                "INSERT INTO connections
                 (id, name, host, user, port, use_kerberos, created_at, tags)
                 VALUES ('11111111-1111-1111-1111-111111111111', 'keepme',
                         'h.example', 'u', 22, 0, '2026-01-01T00:00:00Z', '[]')",
                [],
            )
            .unwrap();
    }

    let db = Database::new(&config).unwrap();
    assert_eq!(db.current_schema_version().unwrap(), SCHEMA_VERSION);
    for table in [
        // v8
        "teams_local",
        "team_wrapped_keys",
        "vault_entries",
        "vault_outbox",
        "audit_outbox",
        "audit_chain",
        "device_keys",
        // v9
        "teams_identity",
        "team_authors",
        "team_approved_devices",
        "team_audit_pending",
    ] {
        let n: i64 = db
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                [table],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1, "missing table {table}");
    }
    assert!(db.connection("keepme").unwrap().is_some());
}

#[test]
fn v10_database_backfills_forward_agent_only_for_local_kerberos() {
    let dir = tempdir().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("test.db"),
        ..Default::default()
    };
    let source_id = "11111111-1111-1111-1111-111111111111";
    {
        // Build a genuine v10 database: no forward_agent column yet.
        let db = Database::open(&config).unwrap();
        db.migrate_v1_create_core_tables().unwrap();
        db.migrate_v2_add_sessions_transport().unwrap();
        db.migrate_v3_create_tags_and_status().unwrap();
        db.migrate_v4_purge_orphans().unwrap();
        db.migrate_v5_session_recordings().unwrap();
        db.migrate_v6_session_context().unwrap();
        db.migrate_v7_inventory_sources().unwrap();
        db.migrate_v8_teams_tables().unwrap();
        db.migrate_v9_teams_trust().unwrap();
        db.migrate_v10_sessions_target().unwrap();
        db.set_schema_version(10).unwrap();

        db.conn
            .execute(
                "INSERT INTO sources (id, name, kind, config, created_at)
                 VALUES (?1, 'team', 'team', '{}', '2026-01-01T00:00:00Z')",
                [source_id],
            )
            .unwrap();
        for (id, name, kerberos, source) in [
            ("aaaaaaaa-1111-1111-1111-111111111111", "local-krb", 1, None),
            (
                "bbbbbbbb-1111-1111-1111-111111111111",
                "local-plain",
                0,
                None,
            ),
            (
                "cccccccc-1111-1111-1111-111111111111",
                "team-krb",
                1,
                Some(source_id),
            ),
        ] {
            db.conn
                .execute(
                    "INSERT INTO connections
                     (id, name, host, user, port, use_kerberos, created_at, tags, source_id)
                     VALUES (?1, ?2, 'h.example', 'u', 22, ?3, '2026-01-01T00:00:00Z', '[]', ?4)",
                    rusqlite::params![id, name, kerberos, source],
                )
                .unwrap();
        }
    }

    let db = Database::new(&config).unwrap();
    assert_eq!(db.current_schema_version().unwrap(), SCHEMA_VERSION);
    let forwarded = |name: &str| db.connection(name).unwrap().unwrap().forward_agent;
    // The owner's existing Kerberos bastions keep working.
    assert!(forwarded("local-krb"));
    assert!(!forwarded("local-plain"));
    // Source-managed rows never inherit agent forwarding.
    assert!(!forwarded("team-krb"));
}

#[test]

fn v9_sessions_keep_their_host_and_gain_a_target() {
    let dir = tempdir().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("test.db"),
        ..Default::default()
    };
    let conn = sample("web");
    {
        let db = Database::open(&config).unwrap();
        db.migrate_v1_create_core_tables().unwrap();
        db.migrate_v2_add_sessions_transport().unwrap();
        db.migrate_v3_create_tags_and_status().unwrap();
        db.migrate_v4_purge_orphans().unwrap();
        db.migrate_v5_session_recordings().unwrap();
        db.migrate_v6_session_context().unwrap();
        db.migrate_v7_inventory_sources().unwrap();
        db.migrate_v8_teams_tables().unwrap();
        db.migrate_v9_teams_trust().unwrap();
        db.set_schema_version(9).unwrap();
        // Raw insert: `add_connection` writes columns v9 does not have yet.
        db.conn
            .execute(
                "INSERT INTO connections
                 (id, name, host, user, port, use_kerberos, created_at, tags)
                 VALUES (?1, 'web', 'h.example.com', 'u', 22, 0,
                         '2026-01-01T00:00:00Z', '[]')",
                [conn.id.to_string()],
            )
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO sessions (id, connection_id, started_at, status, status_kind)
                 VALUES ('s1', ?, '2026-10-01T10:00:00+00:00', '\"Terminated\"', 'terminated')",
                [conn.id.to_string()],
            )
            .unwrap();
    }

    let db = Database::new(&config).unwrap();
    assert_eq!(db.current_schema_version().unwrap(), SCHEMA_VERSION);
    let (linked, target): (Option<String>, Option<String>) = db
        .conn
        .query_row(
            "SELECT connection_id, target FROM sessions WHERE id = 's1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(linked, Some(conn.id.to_string()));
    assert_eq!(target.as_deref(), Some("u@h.example.com:22"));
    let indexes: i64 = db
        .conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND tbl_name = 'sessions'
             AND name LIKE 'idx_sessions_%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(indexes, 9, "indexes are rebuilt with the table");
}

#[test]
fn v14_operator_primitives_crud_and_cascade() {
    use crate::models::{Snippet, SnippetParam, SnippetRisk, Tunnel, TunnelKind, Workspace};

    let dir = tempdir().unwrap();
    let db = open(dir.path());
    assert_eq!(db.current_schema_version().unwrap(), SCHEMA_VERSION);

    let conn = sample("prod-db");
    db.add_connection(&conn).unwrap();

    let tunnel = Tunnel::new(
        "pg-local".into(),
        conn.id,
        TunnelKind::Local,
        "127.0.0.1".into(),
        15432,
        Some("127.0.0.1".into()),
        Some(5432),
        true,
        Some("Postgres tunnel".into()),
    );
    db.add_tunnel(&tunnel).unwrap();
    assert_eq!(db.list_tunnels().unwrap().len(), 1);
    assert_eq!(db.tunnels_for_connection(&conn.id).unwrap().len(), 1);
    assert!(!tunnel.requires_exposure_warning());

    // Removing the host cascades to its tunnels.
    assert!(db.remove_connection("prod-db").unwrap());
    assert!(db.list_tunnels().unwrap().is_empty());

    // Snippet CRUD + usage bump.
    let snippet = Snippet::new(
        "tail-logs".into(),
        "journalctl -u {{unit}} -n {{lines}}".into(),
        Some("Tail systemd unit".into()),
        vec![
            SnippetParam {
                name: "unit".into(),
                description: None,
                default: Some("nginx".into()),
                required: true,
                choices: vec![],
                raw: false,
            },
            SnippetParam {
                name: "lines".into(),
                description: None,
                default: Some("100".into()),
                required: false,
                choices: vec![],
                raw: false,
            },
        ],
        vec!["systemd".into()],
        SnippetRisk::Readonly,
    );
    db.add_snippet(&snippet).unwrap();
    assert!(db.record_snippet_usage("tail-logs").unwrap());
    let loaded_snippet = db.snippet("tail-logs").unwrap().unwrap();
    assert_eq!(loaded_snippet.usage_count, 1);
    assert!(loaded_snippet.last_used.is_some());

    // Workspace upsert & fetch.
    let ws = Workspace::new(
        "oncall".into(),
        Some("Primary triage layout".into()),
        r#"{"version":1,"tabs":[]}"#.into(),
    );
    db.upsert_workspace(&ws).unwrap();
    assert_eq!(db.list_workspaces().unwrap().len(), 1);
    assert!(db.remove_workspace("oncall").unwrap());
    assert!(db.list_workspaces().unwrap().is_empty());
}

#[test]
fn v13_upgrades_cleanly_to_v14() {
    let dir = tempdir().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("v13.db"),
        ..Default::default()
    };
    {
        let db = Database::open(&config).unwrap();
        db.migrate_v1_create_core_tables().unwrap();
        db.migrate_v2_add_sessions_transport().unwrap();
        db.migrate_v3_create_tags_and_status().unwrap();
        db.migrate_v4_purge_orphans().unwrap();
        db.migrate_v5_session_recordings().unwrap();
        db.migrate_v6_session_context().unwrap();
        db.migrate_v7_inventory_sources().unwrap();
        db.migrate_v8_teams_tables().unwrap();
        db.migrate_v9_teams_trust().unwrap();
        db.migrate_v10_sessions_target().unwrap();
        db.migrate_v11_forward_agent().unwrap();
        db.migrate_v12_perf_indexes().unwrap();
        db.migrate_v13_richer_context().unwrap();
        db.set_schema_version(13).unwrap();
    }
    let db = Database::new(&config).unwrap();
    assert_eq!(db.current_schema_version().unwrap(), SCHEMA_VERSION);
    assert!(db.list_tunnels().unwrap().is_empty());
    assert!(db.list_snippets().unwrap().is_empty());
    assert!(db.list_workspaces().unwrap().is_empty());
}
