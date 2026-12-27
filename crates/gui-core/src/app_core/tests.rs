use std::sync::{Arc, Mutex};

use bayesian_ssh::models::Connection;
use uuid::Uuid;

use super::connections::read_cast_preview_lines;
use super::topology::build_topology_from_connections;
use super::{
    AiProposalItem, AppCore, FleetItem, ReplayEntry, TunnelEntry, WorkspaceSummary,
    compute_pqc_summary, scan_ssh_pub_keys_in_dir,
};
use crate::ai_control::AiControlPlane;
use crate::bayesian::ExtendedBayesianEngine;
use crate::broadcast::BroadcastController;
use crate::credentials_live::VaultStatusSnapshot;
use crate::events::{EventBus, OverlayKind, PqcBadge, WorkspaceMode};
use crate::files::LocalFileBrowser;
use crate::pair_client::PairClientHandle;
use crate::pair_ops::PairOpsSession;
use crate::recorder::LiveSessionRecorder;
use crate::replay_player::ReplayPlayer;
use crate::settings_store::PersistedGuiSettings;
use crate::sftp::RemoteSftpState;
use crate::terminal::SessionManager;
use crate::theme::{GpuEffectsConfig, ThemeId};
use crate::topology::{NodeKind, TopologyGraph, TopologyNode};
use crate::transports_live::ExternalTransportRegistry;
use crate::trust_live::TrustWorkbenchState;
use crate::tunnels_live::LiveTunnelManager;

impl AppCore {
    pub(crate) fn with_test_fixtures() -> Self {
        let bus = EventBus::new();
        let sessions = SessionManager::new(bus.clone());
        let recorder = LiveSessionRecorder::new();
        sessions.set_recorder(recorder.clone());
        let remote_sftp = RemoteSftpState::new(bus.clone());
        let live_tunnels = LiveTunnelManager::new(bus.clone());
        let transports = ExternalTransportRegistry::with_bus(bus.clone());
        let pair_client = PairClientHandle::new(bus.clone());
        let trust = TrustWorkbenchState::new(bus.clone());
        let topology = TopologyGraph::seed_sample_fleet();
        let mut bayesian = ExtendedBayesianEngine::new();
        bayesian.seed_defaults();

        let pq_hybrid = PqcBadge::PostQuantum {
            algorithm: "mlkem768x25519-sha256".to_string(),
        };
        let classical = PqcBadge::Classical {
            algorithm: "curve25519-sha256".to_string(),
        };

        let db_session = sessions.open_virtual_session(
            "prod-db-01".to_string(),
            "ssh://pg@prod-db-01.internal:22".to_string(),
            pq_hybrid.clone(),
            true,
            100,
            28,
            "pg@prod-db-01:/var/lib/postgresql$ ",
        );
        let bastion_session = sessions.open_virtual_session(
            "bastion-eu".to_string(),
            "ssh://ops@bastion-eu.internal:22".to_string(),
            pq_hybrid.clone(),
            false,
            100,
            28,
            "ops@bastion-eu:/etc/ssh$ ",
        );
        let k8s_session = sessions.open_virtual_session(
            "k8s/gateway".to_string(),
            "k8s://prod/gateway".to_string(),
            pq_hybrid.clone(),
            true,
            100,
            28,
            "app@gateway:/app$ ",
        );

        let mut broadcast = BroadcastController::new();
        broadcast.add_target(bastion_session, "bastion-eu", false);
        broadcast.add_target(db_session, "prod-db-01", true);
        broadcast.add_target(k8s_session, "k8s/gateway", true);

        let fleet = vec![
            FleetItem {
                id: Uuid::new_v4(),
                name: "bastion-eu".into(),
                host_uri: "ssh://ops@bastion-eu.internal:22".into(),
                source_kind: "SSH".into(),
                pqc: pq_hybrid.clone(),
                online: true,
                latency_ms: Some(14),
                tags: vec!["edge".into(), "eu".into()],
                is_prod: false,
                bastion: None,
                source_id: None,
                source_name: None,
                console_uri: None,
                has_ssh_host: true,
                provider_meta: None,
                local_overrides: Vec::new(),
                stale: false,
            },
            FleetItem {
                id: Uuid::new_v4(),
                name: "prod-db-01".into(),
                host_uri: "ssh://pg@prod-db-01.internal:22".into(),
                source_kind: "SSH".into(),
                pqc: pq_hybrid.clone(),
                online: true,
                latency_ms: Some(22),
                tags: vec!["prod".into(), "postgres".into()],
                is_prod: true,
                bastion: Some("ops@bastion-eu.internal".into()),
                source_id: None,
                source_name: None,
                console_uri: None,
                has_ssh_host: true,
                provider_meta: None,
                local_overrides: Vec::new(),
                stale: false,
            },
            FleetItem {
                id: Uuid::new_v4(),
                name: "pve-lxc-104".into(),
                host_uri: "pve://node01/lxc/104".into(),
                source_kind: "Proxmox".into(),
                pqc: classical.clone(),
                online: true,
                latency_ms: Some(19),
                tags: vec!["proxmox".into(), "staging".into()],
                is_prod: false,
                bastion: None,
                source_id: None,
                source_name: None,
                console_uri: Some("pve://node01/lxc/104".into()),
                has_ssh_host: false,
                provider_meta: None,
                local_overrides: Vec::new(),
                stale: false,
            },
            FleetItem {
                id: Uuid::new_v4(),
                name: "vc01/vm-42".into(),
                host_uri: "vsphere://vc01/vm-42".into(),
                source_kind: "VMware".into(),
                pqc: classical,
                online: true,
                latency_ms: Some(31),
                tags: vec!["vmware".into(), "legacy".into()],
                is_prod: false,
                bastion: None,
                source_id: None,
                source_name: None,
                console_uri: Some("vsphere://vc01/vm-42".into()),
                has_ssh_host: false,
                provider_meta: None,
                local_overrides: Vec::new(),
                stale: false,
            },
            FleetItem {
                id: Uuid::new_v4(),
                name: "k8s/gateway".into(),
                host_uri: "k8s://prod/gateway".into(),
                source_kind: "Kubernetes".into(),
                pqc: pq_hybrid.clone(),
                online: true,
                latency_ms: Some(26),
                tags: vec!["prod".into(), "k8s".into()],
                is_prod: true,
                bastion: None,
                source_id: None,
                source_name: None,
                console_uri: Some("k8s://prod/gateway".into()),
                has_ssh_host: false,
                provider_meta: None,
                local_overrides: Vec::new(),
                stale: false,
            },
            FleetItem {
                id: Uuid::new_v4(),
                name: "ssm/i-0a9f".into(),
                host_uri: "ssm://eu-west-1/i-0a9f".into(),
                source_kind: "AWS SSM".into(),
                pqc: pq_hybrid.clone(),
                online: true,
                latency_ms: Some(48),
                tags: vec!["aws".into(), "zero-ip".into()],
                is_prod: true,
                bastion: None,
                source_id: None,
                source_name: None,
                console_uri: Some("ssm://eu-west-1/i-0a9f".into()),
                has_ssh_host: false,
                provider_meta: None,
                local_overrides: Vec::new(),
                stale: false,
            },
            FleetItem {
                id: Uuid::new_v4(),
                name: "redis-cache".into(),
                host_uri: "docker://redis-cache".into(),
                source_kind: "Docker".into(),
                pqc: pq_hybrid,
                online: true,
                latency_ms: Some(23),
                tags: vec!["docker".into(), "cache".into()],
                is_prod: false,
                bastion: None,
                source_id: None,
                source_name: None,
                console_uri: Some("docker://redis-cache".into()),
                has_ssh_host: false,
                provider_meta: None,
                local_overrides: Vec::new(),
                stale: false,
            },
        ];
        let pqc_summary = compute_pqc_summary(&fleet);

        let ai_proposals = vec![AiProposalItem {
            id: Uuid::new_v4(),
            host: "prod-db-01".into(),
            command: "ALTER SYSTEM SET max_wal_size = '4GB';".into(),
            reason: "Checkpoint spikes detected".into(),
            diff_preview: "- max_wal_size = 1GB\n+ max_wal_size = 4GB".into(),
            risk_level: "medium".into(),
            approved: None,
        }];

        let tunnels = vec![TunnelEntry {
            id: Uuid::new_v4(),
            name: "Postgres Primary".into(),
            spec: "-L 5432:127.0.0.1:5432".into(),
            host: "prod-db-01".into(),
            active: true,
        }];

        Self {
            bus: bus.clone(),
            theme: ThemeId::default(),
            effects: GpuEffectsConfig::default(),
            settings: PersistedGuiSettings::default(),
            mode: WorkspaceMode::Focus,
            overlay: OverlayKind::None,
            active_workspace: "default".to_string(),
            workspaces: vec![WorkspaceSummary {
                name: "default".to_string(),
                host_count: fleet.len(),
                is_active: true,
            }],
            sessions,
            topology,
            broadcast,
            bayesian,
            pair_ops: PairOpsSession::default(),
            pair_client,
            local_files: LocalFileBrowser::new(),
            remote_sftp,
            live_tunnels,
            transports,
            trust,
            replay_player: ReplayPlayer::new(),
            fleet,
            pqc_summary,
            ai_proposals,
            ai_control: AiControlPlane::inert(),
            replays: Vec::new(),
            tunnels,
            snippets: Vec::new(),
            local_ssh_keys: Vec::new(),
            vault_status: VaultStatusSnapshot::default(),
            updater: crate::update_live::LiveUpdater::new(bus.clone()),
            update_state: crate::update_live::UpdateStateSnapshot::idle_for_test(
                bayesian_ssh::services::update::InstallMethod::DevBuild,
            ),
            recorder,
            last_batch_results: Vec::new(),
            session_history: Vec::new(),
            active_session: Some(db_session),
            broadcast_active: false,
            pending_pqc_result: Arc::new(Mutex::new(None)),
            source_syncing: std::collections::HashSet::new(),
            last_source_test: None,
            detected_sources: Vec::new(),
            source_summaries: Vec::new(),
            source_tx: std::sync::mpsc::channel().0,
            source_rx: Mutex::new(std::sync::mpsc::channel().1),
            last_auto_refresh_check: std::time::Instant::now(),
        }
    }
}

#[test]
fn spotlight_filter_respects_query_and_pq_flag() {
    let core = AppCore::with_test_fixtures();
    let all = core.spotlight_filter("", false);
    assert!(all.len() >= 7);

    let pq = core.spotlight_filter("", true);
    assert!(pq.iter().all(|item| item.pqc.is_pq()));
    assert!(pq.len() < all.len());

    let pve = core.spotlight_filter("proxmox", false);
    assert!(!pve.is_empty());
    assert!(pve.iter().any(|item| item.name == "pve-lxc-104"));
}

#[test]
fn ai_proposal_and_tunnel_mutations_work() {
    let mut core = AppCore::with_test_fixtures();
    let prop_id = core.ai_proposals[0].id;
    core.approve_ai_proposal(prop_id, true);
    assert_eq!(core.ai_proposals[0].approved, Some(true));

    let tunnel_id = core.tunnels[0].id;
    let before = core.tunnels[0].active;
    core.toggle_tunnel(tunnel_id);
    assert_eq!(core.tunnels[0].active, !before);
}

#[test]
fn send_input_active_respects_broadcast_and_prod_lock() {
    let mut core = AppCore::with_test_fixtures();
    let palette = core.palette();
    let active_id = core.active_session_id().expect("active session");
    assert_eq!(core.send_input_active(b"echo single\r\n"), 1);

    let active_snap = core
        .sessions
        .snapshot_grid(active_id, &palette)
        .expect("active snapshot");
    let active_text: String = active_snap
        .lines
        .iter()
        .map(|row| row.iter().map(|c| c.ch).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(active_text.contains("echo single"));

    core.set_broadcast_active(true);
    let dispatchable = core.broadcast.dispatchable_targets();
    assert_eq!(dispatchable.len(), 1);
    let sent_locked = core.send_input_active(b"uptime\r\n");
    assert_eq!(sent_locked, 1);

    let bastion_id = dispatchable[0];
    assert_ne!(bastion_id, active_id);
    let bastion_snap = core
        .sessions
        .snapshot_grid(bastion_id, &palette)
        .expect("bastion snapshot");
    let bastion_text: String = bastion_snap
        .lines
        .iter()
        .map(|row| row.iter().map(|c| c.ch).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(bastion_text.contains("uptime"));

    assert!(core.broadcast.unlock_prod("UNLOCK PROD"));
    assert_eq!(core.send_input_active(b"whoami\r\n"), 3);
}

#[test]
fn diagnose_last_error_redacts_secrets() {
    let core = AppCore::with_test_fixtures();
    let active_id = core.active_session_id().expect("active session");
    core.sessions.feed_output(
        active_id,
        b"\x1b]133;A\x07\x1b]133;B\x07psql postgres://admin:superSecretPw@db/app\x1b]133;C\x07Connection refused\n\x1b]133;D;2\x07",
    );

    let diag = core
        .diagnose_last_error(active_id)
        .expect("expected diagnosis result");
    assert_eq!(diag.root_cause, "Connection refused");
    assert!(diag.redactions_applied >= 1);
    assert!(!diag.explanation.contains("superSecretPw"));
    assert!(
        diag.suggested_fix
            .as_deref()
            .is_none_or(|fix| !fix.contains("superSecretPw"))
    );
}

#[test]
fn export_replay_runbook_writes_redacted_markdown() {
    let mut core = AppCore::with_test_fixtures();
    core.replays.push(ReplayEntry {
        id: Uuid::new_v4(),
        host: "staging-api".into(),
        recorded_at: "2026-12-27 10:00 UTC".into(),
        duration_secs: 60,
        pqc_signed: true,
        preview_lines: vec![
            "$ systemctl restart api".into(),
            "$ export DB_URL=postgres://svc:topSecretValue@db:5432/api".into(),
        ],
        cast_path: None,
    });
    let idx = core.replays.len() - 1;
    let tmp = tempfile::tempdir().expect("tempdir");

    let (path, runbook) = core
        .export_replay_runbook_to_dir(idx, tmp.path())
        .expect("export succeeds");
    assert!(path.exists());
    assert_eq!(path.extension().and_then(|e| e.to_str()), Some("md"));

    let written = std::fs::read_to_string(&path).expect("read exported runbook");
    assert!(written.contains("# Runbook: staging-api"));
    assert!(written.contains("systemctl restart api"));
    assert!(!written.contains("topSecretValue"));
    assert!(runbook.redactions_applied >= 1);
    assert_eq!(runbook.snippets.len(), 2);
}

#[test]
fn empty_fleet_reports_zero_pqc_and_local_only_topology() {
    let summary = compute_pqc_summary(&[]);
    assert_eq!(summary.total_hosts, 0);
    assert_eq!(summary.readiness_percent, 0.0);
    assert!(summary.remediation_targets.is_empty());

    let graph = build_topology_from_connections(&[], &[], None);
    assert_eq!(graph.nodes().len(), 1);
    assert_eq!(graph.nodes()[0].kind, NodeKind::LocalWorkstation);
    assert!(graph.edges().is_empty());
}

#[test]
fn topology_from_real_connections_links_bastions_and_hosts() {
    let direct = Connection::new("edge".into(), "edge.example".into(), "ops".into(), 22);
    let mut behind = Connection::new("db".into(), "10.0.0.5".into(), "pg".into(), 5432);
    behind.bastion = Some("jump.example".into());

    let graph = build_topology_from_connections(&[direct.clone(), behind.clone()], &[], None);
    assert_eq!(graph.nodes().len(), 4);
    assert_eq!(
        graph.route_chain_to(&direct.id.to_string()),
        vec!["local".to_string(), direct.id.to_string()]
    );
    assert_eq!(
        graph.route_chain_to(&behind.id.to_string()),
        vec![
            "local".to_string(),
            "bastion:jump.example".to_string(),
            behind.id.to_string(),
        ]
    );
}

#[test]
fn ssh_pub_key_scanner_ignores_private_keys() {
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::write(tmp.path().join("id_ed25519"), b"PRIVATE KEY MATERIAL")
        .expect("write private key");
    std::fs::write(
        tmp.path().join("id_ed25519.pub"),
        b"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITest user@host\n",
    )
    .expect("write ed25519 pub");
    std::fs::write(
        tmp.path().join("id_rsa.pub"),
        b"ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAAB user@host\n",
    )
    .expect("write rsa pub");

    let keys = scan_ssh_pub_keys_in_dir(tmp.path());
    assert_eq!(
        keys,
        vec![
            ("id_ed25519.pub".to_string(), "ssh-ed25519".to_string()),
            ("id_rsa.pub".to_string(), "ssh-rsa".to_string()),
        ]
    );
}

#[test]
fn cast_preview_strips_ansi_and_caps_lines() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let cast_path = tmp.path().join("demo.cast");
    let content = concat!(
        "{\"version\":2,\"width\":80,\"height\":24}\n",
        "[0.1,\"o\",\"\\u001b[32mhello world\\u001b[0m\\r\\nsecond line\\r\\n\"]\n",
        "[0.2,\"i\",\"ignored input\\r\\n\"]\n",
    );
    std::fs::write(&cast_path, content).expect("write cast");

    let lines = read_cast_preview_lines(&cast_path, 12);
    assert_eq!(lines, vec!["hello world", "second line"]);
}

#[test]
fn topology_represents_external_saved_multihop_and_default_bastions() {
    let saved_bastion = Connection::new("bastion-eu".into(), "10.0.0.1".into(), "ops".into(), 22);
    let mut api = Connection::new("api-01".into(), "10.0.1.10".into(), "ubuntu".into(), 22);
    api.bastion = Some("ops@10.0.0.1:22".into());

    let mut db = Connection::new("db-01".into(), "10.0.2.20".into(), "pg".into(), 22);
    db.bastion = Some("ops@jump1.corp:2222,jump2.corp".into());

    let graph = build_topology_from_connections(
        &[saved_bastion.clone(), api.clone(), db.clone()],
        &[],
        None,
    );
    let bastion_nodes: Vec<&TopologyNode> = graph
        .nodes()
        .iter()
        .filter(|n| n.kind == NodeKind::Bastion)
        .collect();
    assert_eq!(bastion_nodes.len(), 3);
    assert!(
        bastion_nodes
            .iter()
            .any(|n| n.id == saved_bastion.id.to_string())
    );
    assert!(bastion_nodes.iter().any(|n| n.id == "bastion:jump1.corp"));
    assert!(bastion_nodes.iter().any(|n| n.id == "bastion:jump2.corp"));

    assert_eq!(
        graph.route_chain_to(&api.id.to_string()),
        vec![
            "local".to_string(),
            saved_bastion.id.to_string(),
            api.id.to_string()
        ]
    );
    assert_eq!(
        graph.route_chain_to(&db.id.to_string()),
        vec![
            "local".to_string(),
            "bastion:jump1.corp".to_string(),
            "bastion:jump2.corp".to_string(),
            db.id.to_string(),
        ]
    );

    let worker = Connection::new("worker-01".into(), "10.0.3.30".into(), "root".into(), 22);
    let default_graph = build_topology_from_connections(
        std::slice::from_ref(&worker),
        &[],
        Some("ops@corp-jump.internal"),
    );
    assert_eq!(
        default_graph.route_chain_to(&worker.id.to_string()),
        vec![
            "local".to_string(),
            "bastion:corp-jump.internal".to_string(),
            worker.id.to_string(),
        ]
    );
}

#[test]
fn workspace_switch_impact_and_safe_teardown_isolate_active_operations() {
    let mut core = AppCore::with_test_fixtures();
    core.active_workspace = "prod-eu".to_string();

    for s in core.sessions.list_sessions() {
        core.sessions.set_session_workspace(s.id, "prod-eu");
    }

    core.set_broadcast_active(true);
    core.broadcast.unlock_prod("UNLOCK PROD");
    assert!(core.broadcast.is_prod_unlocked());

    let impact = core.inspect_workspace_switch_impact();
    assert!(impact.requires_confirmation());
    assert!(impact.active_broadcast);
    assert!(impact.pending_ai_proposals >= 1);
    assert!(impact.active_remote_sessions >= 1);
    assert!(!impact.summary_reasons().is_empty());

    let (prev, disarmed) = core.disarm_transient_state_for_switch("staging");
    assert_eq!(prev, "prod-eu");
    assert!(disarmed);
    assert_eq!(core.active_workspace, "staging");
    assert!(!core.is_broadcast_active());
    assert!(!core.broadcast.is_prod_unlocked());
    assert!(core.ai_proposals.is_empty());

    let sessions = core.sessions.list_sessions();
    assert!(
        !sessions.is_empty(),
        "live sessions must not be force-killed"
    );
    assert!(sessions.iter().all(|s| s.workspace == "prod-eu"));

    let closed = core.sessions.close_sessions_outside_workspace("staging");
    assert_eq!(closed.len(), sessions.len());
    assert!(core.sessions.list_sessions().is_empty());
}
