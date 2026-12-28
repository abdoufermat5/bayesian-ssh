use super::{Database, SCHEMA_VERSION, escape_like};
use crate::config::AppConfig;
use crate::models::Connection;
use tempfile::tempdir;

fn open(dir: &std::path::Path) -> Database {
    let config = AppConfig {
        database_path: dir.join("test.db"),
        ..Default::default()
    };
    Database::new(&config).unwrap()
}

fn sample(name: &str) -> Connection {
    Connection::new(name.into(), "h.example.com".into(), "u".into(), 22)
}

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

#[test]
fn v15_console_meta_overrides_roundtrip_and_source_helpers() {
    use crate::models::{ProviderMeta, Source, SourceKind};

    let dir = tempdir().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("v14.db"),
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

    let mut conn = sample("pve-vm-104");
    conn.console_uri = Some("pve://homelab/pve1/qemu/104".into());
    conn.provider_meta = Some(ProviderMeta {
        provider: Some("proxmox".into()),
        cluster: Some("homelab".into()),
        node: Some("pve1".into()),
        node_host: Some("10.0.0.10".into()),
        resource_kind: Some("qemu".into()),
        resource_id: Some("104".into()),
        status: Some("running".into()),
        pool: Some("prod".into()),
        cpus: Some(4),
        memory_mb: Some(8192),
        jump_via_hypervisor: true,
    });
    conn.mark_override("user");
    conn.mark_override("host");
    conn.mark_override("user"); // deduplicated & sorted
    assert_eq!(conn.local_overrides, vec!["host", "user"]);
    assert!(conn.is_overridden("host"));
    assert!(conn.has_ssh_host());
    assert_eq!(
        conn.effective_console_uri(),
        Some("pve://homelab/pve1/qemu/104")
    );
    db.add_connection(&conn).unwrap();

    let loaded = db.connection("pve-vm-104").unwrap().unwrap();
    assert_eq!(loaded.console_uri, conn.console_uri);
    assert_eq!(loaded.provider_meta, conn.provider_meta);
    assert_eq!(loaded.local_overrides, vec!["host", "user"]);

    // Console-only connection fallback helpers.
    let mut console_only = Connection::new(
        "ct-1".into(),
        "docker://host1/ct-1".into(),
        "root".into(),
        22,
    );
    assert!(!console_only.has_ssh_host());
    assert_eq!(
        console_only.effective_console_uri(),
        Some("docker://host1/ct-1")
    );
    console_only.console_uri = Some("k8s://prod/pod-0".into());
    assert_eq!(
        console_only.effective_console_uri(),
        Some("k8s://prod/pod-0")
    );

    // bulk_set_bastion validates and marks both bastion and bastion_user overridden.
    assert!(
        db.bulk_set_bastion(&[conn.id], Some("-oBadOption"), None)
            .is_err()
    );
    assert_eq!(
        db.bulk_set_bastion(&[conn.id], Some("jump.example"), Some("bastion"))
            .unwrap(),
        1
    );
    let after_bulk = db.connection("pve-vm-104").unwrap().unwrap();
    assert_eq!(after_bulk.bastion.as_deref(), Some("jump.example"));
    assert_eq!(after_bulk.bastion_user.as_deref(), Some("bastion"));
    assert_eq!(
        after_bulk.local_overrides,
        vec!["bastion", "bastion_user", "host", "user"]
    );

    // reset_connection_overrides clears all overrides.
    assert!(db.reset_connection_overrides(conn.id).unwrap());
    assert!(
        db.connection("pve-vm-104")
            .unwrap()
            .unwrap()
            .local_overrides
            .is_empty()
    );

    // update_source and list_source_host_counts.
    let src = Source::new(
        "pve-old".into(),
        SourceKind::Proxmox,
        serde_json::json!({ "url": "https://pve1:8006" }),
    );
    db.add_source(&src).unwrap();
    assert!(
        db.update_source(
            src.id,
            "pve-new",
            &serde_json::json!({ "url": "https://pve2:8006", "jump_via_hypervisor": true })
        )
        .unwrap()
    );
    let updated_src = db.source("pve-new").unwrap().unwrap();
    assert_eq!(updated_src.id, src.id);
    assert_eq!(updated_src.config["jump_via_hypervisor"], true);

    let mut live_h = sample("live-h");
    live_h.source_id = Some(src.id);
    live_h.external_id = Some("qemu:1".into());
    db.add_connection(&live_h).unwrap();

    let mut stale_h = sample("stale-h");
    stale_h.source_id = Some(src.id);
    stale_h.external_id = Some("qemu:2".into());
    stale_h.stale_since = Some(chrono::Utc::now());
    db.add_connection(&stale_h).unwrap();

    let counts = db.list_source_host_counts().unwrap();
    assert_eq!(counts.get(&src.id), Some(&(2, 1)));
}

#[test]
fn v15_upgrades_cleanly_to_v16_with_scheduler_schema_and_cascades() {
    assert_eq!(SCHEMA_VERSION, 16);
    let dir = tempdir().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("v15.db"),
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
        // Run v14 + v15 via apply_migrations step-up from 13? No, call v15 directly after 14.
        db.apply_migrations().unwrap();
        db.set_schema_version(15).unwrap();
        // Reset v16 artifacts if apply_migrations already ran them so we genuinely test v15 -> v16.
        db.conn
            .execute_batch(
                "DROP TABLE IF EXISTS schedule_run_targets;
                 DROP TABLE IF EXISTS schedule_runs;
                 DROP TABLE IF EXISTS scheduled_jobs;",
            )
            .unwrap();
        assert_eq!(db.current_schema_version().unwrap(), 15);
    }

    let db = Database::new(&config).unwrap();
    assert_eq!(db.current_schema_version().unwrap(), SCHEMA_VERSION);
    db.create_indexes().unwrap();

    let table_cols = |table: &str| -> Vec<String> {
        let mut stmt = db
            .conn
            .prepare(&format!("PRAGMA table_info({table})"))
            .unwrap();
        stmt.query_map([], |r| r.get::<_, String>(1))
            .unwrap()
            .map(|r| r.unwrap())
            .collect()
    };

    assert_eq!(
        table_cols("scheduled_jobs"),
        vec![
            "id",
            "name",
            "description",
            "enabled",
            "schedule_kind",
            "schedule_expr",
            "timezone",
            "next_run_at",
            "last_run_at",
            "action_kind",
            "action_json",
            "target_json",
            "allow_prod",
            "allow_destructive",
            "concurrency_policy",
            "missed_run_policy",
            "timeout_secs",
            "max_retries",
            "retry_backoff_secs",
            "ai_analysis_mode",
            "notify_json",
            "created_at",
            "updated_at",
        ]
    );
    assert_eq!(
        table_cols("schedule_runs"),
        vec![
            "id",
            "job_id",
            "trigger_kind",
            "status",
            "attempt",
            "runner_id",
            "lease_expires_at",
            "started_at",
            "finished_at",
            "duration_ms",
            "summary",
            "ai_diagnosis_json",
            "error_message",
        ]
    );
    assert_eq!(
        table_cols("schedule_run_targets"),
        vec![
            "id",
            "run_id",
            "target_name",
            "connection_id",
            "status",
            "exit_code",
            "duration_ms",
            "stdout_text",
            "stderr_text",
            "truncated",
        ]
    );

    for idx in [
        "idx_scheduled_jobs_due",
        "idx_schedule_runs_job_started",
        "idx_schedule_runs_lease",
        "idx_schedule_run_targets_run",
    ] {
        let count: i64 = db
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
                [idx],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 1, "missing index {idx}");
    }

    // Invalid enum CHECK constraints are rejected.
    assert!(
        db.conn
            .execute(
                "INSERT INTO scheduled_jobs (id, name, schedule_kind, schedule_expr, action_kind, action_json, target_json, created_at, updated_at)
                 VALUES ('j-bad', 'bad-kind', 'invalid', '* * * * *', 'command', '{}', '{}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                [],
            )
            .is_err()
    );
    assert!(
        db.conn
            .execute(
                "INSERT INTO scheduled_jobs (id, name, schedule_kind, schedule_expr, action_kind, action_json, target_json, created_at, updated_at)
                 VALUES ('j-bad2', 'bad-action', 'cron', '* * * * *', 'nope', '{}', '{}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                [],
            )
            .is_err()
    );

    // Valid insert + ON DELETE CASCADE verification.
    db.conn
        .execute(
            "INSERT INTO scheduled_jobs (id, name, schedule_kind, schedule_expr, action_kind, action_json, target_json, created_at, updated_at)
             VALUES ('job-1', 'nightly', 'preset', 'daily_0200', 'pqc_audit', '{\"kind\":\"pqc_audit\"}', '{\"kind\":\"all_hosts\"}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
    db.conn
        .execute(
            "INSERT INTO schedule_runs (id, job_id, trigger_kind, status, runner_id, started_at)
             VALUES ('run-1', 'job-1', 'scheduled', 'running', 'runner-a', '2026-01-01T02:00:00Z')",
            [],
        )
        .unwrap();
    db.conn
        .execute(
            "INSERT INTO schedule_run_targets (id, run_id, target_name, status)
             VALUES ('tgt-1', 'run-1', 'web-1', 'succeeded')",
            [],
        )
        .unwrap();

    // Invalid run/target status rejected.
    assert!(
        db.conn
            .execute(
                "INSERT INTO schedule_runs (id, job_id, trigger_kind, status, runner_id, started_at)
                 VALUES ('run-bad', 'job-1', 'manual', 'bogus', 'runner-a', '2026-01-01T02:00:00Z')",
                [],
            )
            .is_err()
    );
    assert!(
        db.conn
            .execute(
                "INSERT INTO schedule_run_targets (id, run_id, target_name, status)
                 VALUES ('tgt-bad', 'run-1', 'web-1', 'bogus')",
                [],
            )
            .is_err()
    );

    // Deleting the job cascades to runs and run targets.
    db.conn
        .execute("DELETE FROM scheduled_jobs WHERE id = 'job-1'", [])
        .unwrap();
    let runs_left: i64 = db
        .conn
        .query_row("SELECT COUNT(*) FROM schedule_runs", [], |r| r.get(0))
        .unwrap();
    let targets_left: i64 = db
        .conn
        .query_row("SELECT COUNT(*) FROM schedule_run_targets", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(runs_left, 0);
    assert_eq!(targets_left, 0);
}
