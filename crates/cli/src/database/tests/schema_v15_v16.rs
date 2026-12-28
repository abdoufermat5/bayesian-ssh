use super::sample;
use crate::config::AppConfig;
use crate::database::{Database, SCHEMA_VERSION};
use crate::models::Connection;
use tempfile::tempdir;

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
