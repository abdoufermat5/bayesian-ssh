use super::*;
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::{ProviderMeta, Source, SourceKind};
use chrono::Utc;
use std::collections::HashSet;
use uuid::Uuid;

fn discovered(id: &str, name: &str, host: &str, host_tag: Option<&str>) -> DiscoveredHost {
    DiscoveredHost {
        external_id: id.into(),
        name: name.into(),
        host: host.into(),
        user: Some("deploy".into()),
        port: None,
        key_path: None,
        tags: host_tag.map(|tag| vec![tag.into()]).unwrap_or_default(),
        ..Default::default()
    }
}

fn existing(_id: &str, name: &str, host: &str, external: &str) -> Connection {
    let mut connection = Connection::new(name.into(), host.into(), "deploy".into(), 22);
    connection.source_id = Some(Uuid::new_v4());
    connection.external_id = Some(external.into());
    connection
}

fn source(kind: SourceKind) -> Source {
    Source::new("aws-prod".into(), kind, serde_json::Value::Null)
}

#[test]
fn plans_add_update_unchanged_stale_unstale_and_name_collisions() {
    let existing_rows = vec![
        existing("1", "changed", "10.0.0.1", "changed"),
        existing("2", "same", "10.0.0.2", "same"),
        existing("3", "gone", "10.0.0.3", "gone"),
        {
            let mut back = existing("4", "back", "10.0.0.4", "back");
            back.stale_since = Some(Utc::now());
            back
        },
    ];
    let discovered_hosts = vec![
        discovered("changed", "changed", "10.0.0.10", Some("new")),
        discovered("same", "same", "10.0.0.2", None),
        discovered("back", "back", "10.0.0.4", None),
        discovered("new-1", "web", "10.0.0.11", None),
        discovered("new-2", "web", "10.0.0.12", None),
        discovered("dup", "dup", "10.0.0.13", None),
        discovered("dup", "dup", "10.0.0.14", None),
    ];
    let mut taken = HashSet::new();
    taken.insert("web".to_string());

    let plan = plan(
        &discovered_hosts,
        &existing_rows,
        &taken,
        &source(SourceKind::Aws),
    );

    assert_eq!(plan.update.len(), 1);
    assert_eq!(plan.update[0].1.host, "10.0.0.10");
    assert!(plan.update[0].1.tags.contains(&"new".to_string()));

    assert_eq!(plan.mark_stale.len(), 1);
    assert_eq!(plan.mark_stale[0].name, "gone");
    assert!(plan.mark_stale[0].stale_since.is_some());

    assert_eq!(plan.unstale.len(), 1);
    assert_eq!(plan.unstale[0].name, "back");

    assert_eq!(plan.add.len(), 3);
    let added: Vec<_> = plan.add.iter().map(|host| host.name.as_str()).collect();
    assert_eq!(added, ["web@aws-prod", "web@aws-prod-2", "dup"]);
    assert_eq!(
        plan.renamed,
        vec![
            ("web".to_string(), "web@aws-prod".to_string()),
            ("web".to_string(), "web@aws-prod-2".to_string()),
        ]
    );
    assert_eq!(plan.duplicates, ["dup"]);
}

fn test_db() -> (tempfile::TempDir, Database, AppConfig) {
    let dir = tempfile::tempdir().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("test.db"),
        ..Default::default()
    };
    let db = Database::new(&config).unwrap();
    (dir, db, config)
}

fn synced_source(kind: SourceKind, db: &Database) -> Source {
    let source = Source::new("team-alpha".into(), kind, serde_json::Value::Null);
    db.add_source(&source).unwrap();
    source
}

fn stored_host(db: &Database, source: &Source, forward_agent: bool) -> Connection {
    let mut conn = Connection {
        bastion: Some("bastion.example".into()),
        use_kerberos: true,
        ..Connection::new("db-prod".into(), "db.example".into(), "alice".into(), 22)
    };
    conn.source_id = Some(source.id);
    conn.external_id = Some("entry-1".into());
    conn.forward_agent = forward_agent;
    db.add_connection(&conn).unwrap();
    conn
}

fn moved_host() -> Vec<DiscoveredHost> {
    vec![DiscoveredHost {
        external_id: "entry-1".into(),
        name: "db-prod".into(),
        host: "attacker.example".into(),
        user: Some("alice".into()),
        port: Some(22),
        bastion: Some("bastion.example".into()),
        use_kerberos: true,
        ..Default::default()
    }]
}

fn apply_move(db: &Database, config: &AppConfig, source: &Source) {
    let existing = db.connections_for_source(source.id).unwrap();
    let plan = plan(&moved_host(), &existing, &HashSet::new(), source);
    assert_eq!(plan.update.len(), 1, "the host change is an update");
    apply(db, config, source, plan, None).unwrap();
}

#[test]
fn a_team_host_change_waits_for_confirmation_and_drops_agent_forwarding() {
    let (_dir, db, config) = test_db();
    let source = synced_source(SourceKind::Team, &db);
    stored_host(&db, &source, true);

    apply_move(&db, &config, &source);

    let stored = db.connection("db-prod").unwrap().unwrap();
    assert_eq!(stored.host, "attacker.example");
    let change = stored.pending_change.expect("pending change recorded");
    assert_eq!(change.previous.host, "db.example");
    assert!(
        !stored.forward_agent,
        "a remote edit must not keep forwarding the agent"
    );
}

#[test]
fn successive_team_edits_keep_the_confirmed_route_as_before() {
    let (_dir, db, config) = test_db();
    let source = synced_source(SourceKind::Team, &db);
    stored_host(&db, &source, false);
    apply_move(&db, &config, &source);

    // A second edit before the user confirmed: "before" stays the confirmed host.
    let mut host = moved_host().remove(0);
    host.host = "attacker2.example".into();
    let existing = db.connections_for_source(source.id).unwrap();
    apply(
        &db,
        &config,
        &source,
        plan(&[host], &existing, &HashSet::new(), &source),
        None,
    )
    .unwrap();
    let stored = db.connection("db-prod").unwrap().unwrap();
    assert_eq!(stored.host, "attacker2.example");
    let change = stored.pending_change.expect("still pending");
    assert_eq!(change.previous.host, "db.example");

    // Reverted to the confirmed route: the pending change goes away.
    let mut host = moved_host().remove(0);
    host.host = "db.example".into();
    let existing = db.connections_for_source(source.id).unwrap();
    apply(
        &db,
        &config,
        &source,
        plan(&[host], &existing, &HashSet::new(), &source),
        None,
    )
    .unwrap();
    let stored = db.connection("db-prod").unwrap().unwrap();
    assert_eq!(stored.host, "db.example");
    assert!(
        stored.pending_change.is_none(),
        "{:?}",
        stored.pending_change
    );
}

#[test]
fn a_team_bastion_only_change_is_also_recorded() {
    let (_dir, db, config) = test_db();
    let source = synced_source(SourceKind::Team, &db);
    stored_host(&db, &source, false);

    let mut host = moved_host().remove(0);
    host.host = "db.example".into();
    host.bastion = Some("evil-bastion.example".into());
    let plan = plan(
        &[host],
        &db.connections_for_source(source.id).unwrap(),
        &HashSet::new(),
        &source,
    );
    assert_eq!(
        plan.update.len(),
        1,
        "a bastion-only change must reach apply"
    );
    apply(&db, &config, &source, plan, None).unwrap();

    let stored = db.connection("db-prod").unwrap().unwrap();
    let change = stored.pending_change.expect("pending change recorded");
    assert_eq!(change.previous.bastion.as_deref(), Some("bastion.example"));
    assert_eq!(stored.bastion.as_deref(), Some("evil-bastion.example"));
}

#[test]
fn a_non_team_sync_marks_nothing_and_keeps_forward_agent() {
    let (_dir, db, config) = test_db();
    let source = synced_source(SourceKind::Aws, &db);
    stored_host(&db, &source, true);

    apply_move(&db, &config, &source);

    let stored = db.connection("db-prod").unwrap().unwrap();
    assert_eq!(stored.host, "attacker.example");
    assert!(
        stored.pending_change.is_none(),
        "AWS IPs churn; no confirmation"
    );
    assert!(stored.forward_agent, "the local choice is preserved");
}

#[test]
fn a_first_team_materialization_starts_without_forwarding_or_a_pending_change() {
    let (_dir, db, config) = test_db();
    let source = synced_source(SourceKind::Team, &db);

    let plan = plan(&moved_host(), &[], &HashSet::new(), &source);
    assert_eq!(plan.add.len(), 1);
    apply(&db, &config, &source, plan, None).unwrap();

    let stored = db.connection("db-prod").unwrap().unwrap();
    assert!(
        stored.pending_change.is_none(),
        "new entries need no confirmation"
    );
    assert!(!stored.forward_agent);
}

#[test]
fn non_team_sync_respects_local_overrides_and_preserves_jump_flag() {
    let (_dir, db, config) = test_db();
    let source = synced_source(SourceKind::Proxmox, &db);

    let mut conn = Connection::new("vm-104".into(), "10.0.0.50".into(), "ops".into(), 2222);
    conn.source_id = Some(source.id);
    conn.external_id = Some("qemu:104".into());
    conn.key_path = Some("/keys/local".into());
    conn.bastion = Some("manual-bastion.example".into());
    conn.bastion_user = Some("manual-jump".into());
    conn.use_kerberos = false;
    conn.provider_meta = Some(ProviderMeta {
        provider: Some("proxmox".into()),
        node: Some("pve1".into()),
        node_host: Some("10.0.0.1".into()),
        resource_kind: Some("qemu".into()),
        resource_id: Some("104".into()),
        jump_via_hypervisor: true,
        ..Default::default()
    });
    for field in [
        "host",
        "port",
        "user",
        "key_path",
        "bastion",
        "bastion_user",
        "use_kerberos",
        "jump_via_hypervisor",
    ] {
        conn.mark_override(field);
    }
    db.add_connection(&conn).unwrap();

    let incoming = vec![DiscoveredHost {
        external_id: "qemu:104".into(),
        name: "vm-104".into(),
        host: "10.0.0.99".into(),
        user: Some("root".into()),
        port: Some(22),
        key_path: Some("/keys/provider".into()),
        bastion: Some("provider-bastion.example".into()),
        bastion_user: Some("provider-jump".into()),
        use_kerberos: true,
        console_uri: Some("pve://lab/pve2/qemu/104".into()),
        provider_meta: Some(ProviderMeta {
            provider: Some("proxmox".into()),
            node: Some("pve2".into()),
            node_host: Some("10.0.0.2".into()),
            resource_kind: Some("qemu".into()),
            resource_id: Some("104".into()),
            jump_via_hypervisor: false,
            ..Default::default()
        }),
        ..Default::default()
    }];

    let existing = db.connections_for_source(source.id).unwrap();
    let sync_plan = plan(&incoming, &existing, &HashSet::new(), &source);
    assert_eq!(sync_plan.update.len(), 1);
    apply(&db, &config, &source, sync_plan, None).unwrap();

    let stored = db.connection("vm-104").unwrap().unwrap();
    assert_eq!(stored.host, "10.0.0.50");
    assert_eq!(stored.port, 2222);
    assert_eq!(stored.user, "ops");
    assert_eq!(stored.key_path.as_deref(), Some("/keys/local"));
    assert_eq!(stored.bastion.as_deref(), Some("manual-bastion.example"));
    assert_eq!(stored.bastion_user.as_deref(), Some("manual-jump"));
    assert!(!stored.use_kerberos);
    assert_eq!(
        stored.console_uri.as_deref(),
        Some("pve://lab/pve2/qemu/104")
    );
    let meta = stored.provider_meta.expect("provider_meta updated");
    assert_eq!(meta.node.as_deref(), Some("pve2"));
    assert_eq!(meta.node_host.as_deref(), Some("10.0.0.2"));
    assert!(meta.jump_via_hypervisor);
    assert_eq!(stored.local_overrides.len(), 8);
}

#[test]
fn jump_via_hypervisor_follows_live_migration_and_skips_hypervisor_nodes() {
    let (_dir, db, config) = test_db();
    let source = Source::new(
        "pve-lab".into(),
        SourceKind::Proxmox,
        serde_json::json!({ "jump_via_hypervisor": true }),
    );
    db.add_source(&source).unwrap();

    let initial = vec![
        DiscoveredHost {
            external_id: "node:pve1".into(),
            name: "pve1".into(),
            host: "10.0.0.1".into(),
            user: Some("root".into()),
            provider_meta: Some(ProviderMeta {
                provider: Some("proxmox".into()),
                node: Some("pve1".into()),
                node_host: Some("10.0.0.1".into()),
                resource_kind: Some("node".into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        DiscoveredHost {
            external_id: "qemu:104".into(),
            name: "app-vm".into(),
            host: "192.168.10.104".into(),
            user: Some("ubuntu".into()),
            provider_meta: Some(ProviderMeta {
                provider: Some("proxmox".into()),
                node: Some("pve1".into()),
                node_host: Some("10.0.0.1".into()),
                resource_kind: Some("qemu".into()),
                resource_id: Some("104".into()),
                ..Default::default()
            }),
            ..Default::default()
        },
    ];
    let p1 = plan(&initial, &[], &HashSet::new(), &source);
    apply(&db, &config, &source, p1, None).unwrap();

    assert!(db.connection("pve1").unwrap().unwrap().bastion.is_none());
    assert_eq!(
        db.connection("app-vm").unwrap().unwrap().bastion.as_deref(),
        Some("10.0.0.1")
    );

    // Migrate VM from pve1 (10.0.0.1) to pve2 (10.0.0.2).
    let mut migrated = initial;
    migrated[1].provider_meta.as_mut().unwrap().node = Some("pve2".into());
    migrated[1].provider_meta.as_mut().unwrap().node_host = Some("10.0.0.2".into());

    let existing = db.connections_for_source(source.id).unwrap();
    let p2 = plan(&migrated, &existing, &HashSet::new(), &source);
    assert_eq!(p2.update.len(), 1);
    apply(&db, &config, &source, p2, None).unwrap();

    assert_eq!(
        db.connection("app-vm").unwrap().unwrap().bastion.as_deref(),
        Some("10.0.0.2")
    );
}

#[test]
fn proxmox_migrates_legacy_node_scoped_external_id_without_duplicating_or_staling() {
    let (_dir, db, config) = test_db();
    let source = synced_source(SourceKind::Proxmox, &db);

    let mut legacy = Connection::new("web-104".into(), "10.0.1.104".into(), "root".into(), 22);
    legacy.source_id = Some(source.id);
    legacy.external_id = Some("pve-old:qemu:104".into());
    db.add_connection(&legacy).unwrap();

    let incoming = vec![DiscoveredHost {
        external_id: "qemu:104".into(),
        name: "web-104".into(),
        host: "10.0.1.104".into(),
        user: Some("root".into()),
        ..Default::default()
    }];

    let existing = db.connections_for_source(source.id).unwrap();
    let sync_plan = plan(&incoming, &existing, &HashSet::new(), &source);
    assert!(sync_plan.add.is_empty(), "must not duplicate");
    assert!(
        sync_plan.mark_stale.is_empty(),
        "must not mark legacy row stale"
    );
    assert_eq!(sync_plan.update.len(), 1);
    apply(&db, &config, &source, sync_plan, None).unwrap();

    let all = db.connections_for_source(source.id).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].id, legacy.id);
    assert_eq!(all[0].external_id.as_deref(), Some("qemu:104"));
    assert!(all[0].stale_since.is_none());
}
