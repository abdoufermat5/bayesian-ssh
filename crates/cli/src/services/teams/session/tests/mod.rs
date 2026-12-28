use super::audit::AuditQuery;
use super::billing::{explain, org_message};
use super::handle::Session;
use super::identity::{EmailCodePrompt, InitParams, init_interactive, load_identity};
use super::local::{link_to_team_source, materialize_into};
use super::removal::{ApprovedDevices, plan_removal};
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::{Connection, Source, SourceKind};
use crate::services::teams::VaultView;
use crate::services::teams::client::TeamsError;
use crate::services::teams::crypto::{self, DeviceKeys};
use crate::services::teams::store::{TeamLocal, TeamsStore};
use anyhow::Result;
use bssh_teams_proto::api::{
    AuditKind, ConnectionRecord, DeviceInfo, EmailCodeResponse, ErrorCode, Member, MemberKind,
    Role, TeamInfo,
};
use bssh_teams_proto::wire::{Fixed, PublicKey32};
use chrono::{DateTime, Utc};
use rusqlite::params;
use std::collections::HashMap;
use std::sync::Arc;
use uuid::Uuid;

fn shared_record(c: &Connection) -> super::super::TeamConnection {
    super::super::TeamConnection {
        entry_id: Uuid::new_v4(),
        revision: 1,
        pending: false,
        record: ConnectionRecord {
            name: c.name.clone(),
            host: c.host.clone(),
            user: c.user.clone(),
            port: c.port,
            bastion: c.bastion.clone(),
            bastion_user: c.bastion_user.clone(),
            use_kerberos: c.use_kerberos,
            tags: c.tags.clone(),
            notes: None,
        },
    }
}

fn team_db() -> (tempfile::TempDir, Database, AppConfig, Uuid, Source) {
    let dir = tempfile::tempdir().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("bssh.db"),
        ..AppConfig::default()
    };
    let db = Database::new(&config).unwrap();
    let team_id = Uuid::new_v4();
    let source = Source::new(
        "homelab".into(),
        SourceKind::Team,
        serde_json::json!({ "team_id": team_id.to_string() }),
    );
    db.add_source(&source).unwrap();
    (dir, db, config, team_id, source)
}

fn local_backup(db: &Database) -> Connection {
    let mut c = Connection {
        key_path: Some("/home/me/.ssh/id_rsa".into()),
        ..Connection::new(
            "backup-pc".into(),
            "10.8.0.10".into(),
            "abdoufermat".into(),
            22,
        )
    };
    c.forward_agent = true;
    db.add_connection(&c).unwrap();
    c
}

#[test]
fn sharing_links_the_local_connection_instead_of_adding_a_copy() {
    let (_dir, db, config, team_id, source) = team_db();
    let local = local_backup(&db);

    let entry_id = link_to_team_source(&db, &source, &local).unwrap();
    let mut shared = shared_record(&local);
    shared.entry_id = entry_id;
    let view = VaultView {
        connections: vec![shared],
        ..VaultView::default()
    };
    materialize_into(&db, &config, team_id, &view).unwrap();

    let all = db.list_connections(None, false).unwrap();
    assert_eq!(
        all.len(),
        1,
        "{:?}",
        all.iter().map(|c| &c.name).collect::<Vec<_>>()
    );
    let linked = db.connection("backup-pc").unwrap().unwrap();
    assert_eq!(
        linked.id, local.id,
        "the user's own connection, not a new one"
    );
    assert_eq!(linked.source_id, Some(source.id));
    assert_eq!(linked.external_id, Some(entry_id.to_string()));
    // Local-only settings survive, and an unchanged route asks nothing.
    assert_eq!(linked.key_path.as_deref(), Some("/home/me/.ssh/id_rsa"));
    assert!(linked.forward_agent);
    assert!(linked.pending_change.is_none());

    // A teammate's edit now reaches it, behind the confirmation.
    let mut moved = view.connections[0].clone();
    moved.record.host = "10.10.10.30".into();
    moved.revision = 2;
    let view = VaultView {
        connections: vec![moved],
        ..VaultView::default()
    };
    materialize_into(&db, &config, team_id, &view).unwrap();
    let moved = db.connection("backup-pc").unwrap().unwrap();
    assert_eq!(moved.host, "10.10.10.30");
    assert_eq!(moved.pending_change.unwrap().previous.host, "10.8.0.10");
    assert!(!moved.forward_agent);
}

#[test]
fn sharing_again_adopts_the_copy_an_earlier_share_left() {
    let (_dir, db, config, team_id, source) = team_db();
    let local = local_backup(&db);
    // Before the fix: the share's sync added the entry as `backup-pc@homelab`.
    let earlier = shared_record(&local);
    let view = VaultView {
        connections: vec![earlier.clone()],
        ..VaultView::default()
    };
    materialize_into(&db, &config, team_id, &view).unwrap();
    assert!(db.connection("backup-pc@homelab").unwrap().is_some());

    let entry_id = link_to_team_source(&db, &source, &local).unwrap();
    assert_eq!(
        entry_id, earlier.entry_id,
        "the existing vault entry is reused"
    );
    materialize_into(&db, &config, team_id, &view).unwrap();

    let names: Vec<String> = db
        .list_connections(None, false)
        .unwrap()
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert_eq!(names, ["backup-pc"]);
    let linked = db.connection("backup-pc").unwrap().unwrap();
    assert_eq!(linked.id, local.id);
    assert_eq!(linked.external_id, Some(earlier.entry_id.to_string()));
}

fn api_error(status: u16, code: ErrorCode, message: &str) -> TeamsError {
    TeamsError::Api {
        status,
        error: bssh_teams_proto::api::ApiError {
            code,
            message: message.into(),
        },
    }
}

#[test]
fn org_errors_keep_the_server_rule() {
    let forbidden = org_message(api_error(
        403,
        ErrorCode::Forbidden,
        "only an owner of the organization can manage billing",
    ));
    assert_eq!(
        forbidden.to_string(),
        "only an owner of the organization can manage billing"
    );
    assert_eq!(explain(&forbidden), None, "no generic hint over it");

    let last_owner = org_message(api_error(
        409,
        ErrorCode::Conflict,
        "the organization must keep at least one owner",
    ));
    assert_eq!(
        last_owner.to_string(),
        "the organization must keep at least one owner"
    );

    // Credentials keep their actionable hint.
    let unauthorized = org_message(api_error(401, ErrorCode::Unauthorized, "unauthorized"));
    assert!(explain(&unauthorized).is_some());
}

fn pk(b: u8) -> PublicKey32 {
    PublicKey32::from([b; 32])
}

fn device(n: u8, revoked: bool) -> DeviceInfo {
    DeviceInfo {
        device_id: Uuid::from_u128(n as u128),
        account_id: Uuid::nil(),
        name: format!("dev{n}"),
        x25519_public: pk(n),
        ed25519_public: pk(n + 100),
        created_at: Utc::now(),
        revoked_at: revoked.then(Utc::now),
    }
}

fn member(n: u128, email: &str, devices: Vec<DeviceInfo>) -> Member {
    Member {
        kind: Default::default(),
        member_id: Uuid::from_u128(1000 + n),
        account_id: Uuid::from_u128(2000 + n),
        email: email.into(),
        role: Role::Member,
        devices,
        joined_at: Utc::now(),
    }
}

fn approve(map: &mut ApprovedDevices, d: &DeviceInfo) {
    map.insert(d.device_id, ("x".into(), d.x25519_public, d.ed25519_public));
}

#[test]
fn plan_splits_recipients_and_blocking() {
    let (a, b, c, gone) = (
        device(1, false),
        device(2, false),
        device(3, false),
        device(4, true),
    );
    let members = vec![
        member(1, "admin@x.io", vec![a.clone()]),
        member(2, "bob@x.io", vec![b.clone(), gone]),
        member(3, "carol@x.io", vec![c.clone()]),
    ];
    let mut approved = HashMap::new();
    approve(&mut approved, &a);
    approve(&mut approved, &b);
    let p = plan_removal(&members, " Bob@X.io ", &approved, 3, 5).unwrap();
    assert_eq!(p.email, "bob@x.io");
    assert_eq!(p.next_key_version, 4);
    assert_eq!(p.shared_hosts, 5);
    assert_eq!(p.removed_devices.len(), 1, "revoked devices are skipped");
    assert!(p.removed_devices[0].approved);
    assert_eq!(p.recipients.len(), 1);
    assert_eq!(p.recipients[0].email, "admin@x.io");
    assert_eq!(p.blocking.len(), 1);
    assert_eq!(p.blocking[0].email, "carol@x.io");
    assert!(!p.blocking[0].approved);
}

#[test]
fn changed_keys_block_rotation() {
    let a = device(1, false);
    let b = device(2, false);
    let members = vec![
        member(1, "a@x.io", vec![a.clone()]),
        member(2, "b@x.io", vec![b]),
    ];
    let mut approved = HashMap::new();
    let mut stale = a.clone();
    stale.x25519_public = pk(99);
    approve(&mut approved, &stale);
    let p = plan_removal(&members, "b@x.io", &approved, 1, 0).unwrap();
    assert!(p.recipients.is_empty());
    assert_eq!(p.blocking.len(), 1);
}

#[test]
fn unknown_member_is_an_error() {
    let members = vec![member(1, "a@x.io", vec![])];
    assert!(plan_removal(&members, "nobody@x.io", &HashMap::new(), 1, 0).is_err());
}

mod audit_cases;
mod cases;
