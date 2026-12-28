use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::Database;

use super::vault_backup::{
    create_connection_in_db, duplicate_connection_in_db, update_connection_in_db,
};
use super::{AppCore, ConnectionInput};
use crate::events::{EventBus, OverlayKind, PqcBadge, WorkspaceMode};
use crate::settings_store::{DockItemId, EnabledModules};
use crate::terminal::SessionManager;

fn temp_db() -> (tempfile::TempDir, Database) {
    let dir = tempfile::tempdir().expect("tempdir");
    let env_path = dir.path().to_string_lossy().into_owned();
    let cfg = AppConfig::default_for_env(&env_path);
    let db = Database::new(&cfg).expect("open temp sqlite db");
    (dir, db)
}

#[test]
fn connection_input_create_and_update_roundtrip() {
    let (_dir, db) = temp_db();
    let created = create_connection_in_db(
        &db,
        ConnectionInput {
            name: "prod-api-01".into(),
            host: "10.10.0.15".into(),
            user: "deploy".into(),
            port: 2222,
            key_path: Some("~/.ssh/id_ed25519".into()),
            bastion: Some("jump.corp.internal".into()),
            bastion_user: Some("ops".into()),
            tags: vec!["prod".into(), "api".into()],
            forward_agent: true,
            use_kerberos: false,
            jump_via_hypervisor: None,
        },
    )
    .expect("create connection");

    assert_eq!(created.name, "prod-api-01");
    assert_eq!(created.port, 2222);
    assert_eq!(created.key_path.as_deref(), Some("~/.ssh/id_ed25519"));
    assert_eq!(created.bastion.as_deref(), Some("jump.corp.internal"));
    assert_eq!(created.bastion_user.as_deref(), Some("ops"));
    assert!(created.forward_agent);
    assert!(!created.use_kerberos);

    let updated = update_connection_in_db(
        &db,
        created.id,
        ConnectionInput {
            name: "prod-api-01".into(),
            host: "10.10.0.99".into(),
            user: "admin".into(),
            port: 0,
            key_path: None,
            bastion: None,
            bastion_user: None,
            tags: vec!["staging".into()],
            forward_agent: false,
            use_kerberos: true,
            jump_via_hypervisor: None,
        },
    )
    .expect("update connection");

    assert_eq!(updated.id, created.id);
    assert_eq!(updated.host, "10.10.0.99");
    assert_eq!(updated.user, "admin");
    assert_eq!(updated.port, 22);
    assert!(updated.key_path.is_none());
    assert!(updated.bastion.is_none());
    assert!(!updated.forward_agent);
    assert!(updated.use_kerberos);
    assert_eq!(updated.tags, vec!["staging".to_string()]);
}

#[test]
fn duplicate_connection_generates_deduplicated_copy_names() {
    let (_dir, db) = temp_db();
    let orig = create_connection_in_db(
        &db,
        ConnectionInput {
            name: "edge-eu".into(),
            host: "edge.example.com".into(),
            user: "ops".into(),
            port: 22,
            key_path: Some("~/.ssh/id_edge".into()),
            bastion: Some("bastion.example.com".into()),
            bastion_user: Some("jump".into()),
            tags: vec!["edge".into()],
            forward_agent: true,
            use_kerberos: true,
            jump_via_hypervisor: None,
        },
    )
    .expect("create original");

    let copy1 = duplicate_connection_in_db(&db, orig.id).expect("first duplicate");
    assert_ne!(copy1.id, orig.id);
    assert_eq!(copy1.name, "edge-eu-copy");
    assert_eq!(copy1.host, orig.host);
    assert_eq!(copy1.key_path, orig.key_path);
    assert_eq!(copy1.bastion, orig.bastion);
    assert_eq!(copy1.bastion_user, orig.bastion_user);
    assert_eq!(copy1.forward_agent, orig.forward_agent);
    assert_eq!(copy1.use_kerberos, orig.use_kerberos);

    let copy2 = duplicate_connection_in_db(&db, orig.id).expect("second duplicate");
    assert_ne!(copy2.id, orig.id);
    assert_ne!(copy2.id, copy1.id);
    assert_eq!(copy2.name, "edge-eu-copy-2");
}

#[test]
fn enabled_modules_defaults_enable_all_v3_surfaces() {
    let modules = EnabledModules::default();
    assert!(modules.files);
    assert!(modules.tunnels);
    assert!(modules.snippets);
    assert!(modules.pair_ops);
    assert!(modules.ai_jail);
    assert!(modules.trust);
    assert!(modules.teams);
    assert!(modules.replay);
    assert!(modules.scheduler);
    assert!(modules.credentials_vault);
    assert!(modules.kerberos);
    assert!(modules.cloud_sources);

    for item in DockItemId::ALL {
        assert!(modules.is_dock_item_enabled(item));
    }
    assert!(modules.is_mode_enabled(WorkspaceMode::Files));
    assert!(modules.is_mode_enabled(WorkspaceMode::AiJail));
    assert!(modules.is_mode_enabled(WorkspaceMode::Trust));
    assert!(modules.is_mode_enabled(WorkspaceMode::Replay));
    assert!(modules.is_mode_enabled(WorkspaceMode::Scheduler));
    assert_ne!(OverlayKind::Shortcuts, OverlayKind::None);
}

#[test]
fn terminal_search_lines_and_last_command_block_work() {
    let bus = EventBus::new();
    let sessions = SessionManager::new(bus);
    let id = sessions.open_virtual_session(
        "test-box".into(),
        "ssh://ops@test-box:22".into(),
        PqcBadge::Unknown,
        false,
        80,
        10,
        "alpha line\r\nBeta Match Here\r\ngamma\r\n",
    );

    assert!(sessions.search_lines(id, "   ").is_empty());
    assert_eq!(sessions.search_lines(id, "beta match"), vec![1]);
    assert!(sessions.last_command_block(id).is_none());

    sessions.feed_output(
        id,
        b"\x1b]133;A\x07\x1b]133;B\x07uptime\x1b]133;C\x07up 10 days\r\n\x1b]133;D;0\x07",
    );
    let block = sessions
        .last_command_block(id)
        .expect("expected completed command block");
    assert_eq!(block.command, "uptime");
    assert_eq!(block.exit_code, Some(0));
}

#[test]
fn delete_workspace_rejects_default_and_active_and_explains_host_rank() {
    let mut core = AppCore::with_test_fixtures();
    assert!(core.delete_workspace("default").is_err());
    core.active_workspace = "staging".to_string();
    assert!(core.delete_workspace("staging").is_err());
    assert!(core.delete_workspace("../escape").is_err());

    let db_id = core
        .fleet
        .iter()
        .find(|item| item.name == "prod-db-01")
        .expect("prod-db-01 fixture")
        .id;
    let explanation = core.explain_host_rank(db_id);
    assert!(explanation.contains("prod-db-01"));
    assert!(explanation.contains("PQ"));
    assert!(explanation.contains("tags: prod, postgres"));
}
