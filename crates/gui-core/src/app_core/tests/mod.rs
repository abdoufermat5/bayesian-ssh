mod broadcast;
mod sessions;

use std::sync::{Arc, Mutex};

use uuid::Uuid;

use super::{
    AiProposalItem, AppCore, FleetItem, TunnelEntry, WorkspaceSummary, compute_pqc_summary,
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
use crate::topology::TopologyGraph;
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
            scheduler: crate::scheduler_live::LiveScheduler::new(
                "default".to_string(),
                bus.clone(),
            ),
            scheduler_snapshot: crate::scheduler_live::SchedulerSnapshot::default(),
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
            last_tunnel_revision: 0,
            last_pair_revision: 0,
        }
    }
}

#[test]
fn poll_background_updates_gates_tunnel_and_pair_sync_by_revision() {
    let mut core = AppCore::with_test_fixtures();
    let tunnel_id = core.tunnels[0].id;
    assert!(core.tunnels[0].active);

    // Idle tick: neither tunnel nor pair revisions moved.
    assert!(!core.poll_background_updates());
    assert_eq!(core.last_tunnel_revision, 0);
    assert_eq!(core.last_pair_revision, 0);

    // Mutate live tunnel state -> revision bumps -> poll applies inactive status once.
    core.live_tunnels
        .stop_tunnel(tunnel_id)
        .expect("stop tunnel");
    assert!(core.poll_background_updates());
    assert!(!core.tunnels[0].active);
    assert_eq!(core.last_tunnel_revision, core.live_tunnels.revision());

    // Subsequent idle tick sees unchanged revision and returns false.
    assert!(!core.poll_background_updates());

    // Mutate pair client state -> revision bumps -> poll advances last_pair_revision.
    let before_pair_rev = core.pair_client.revision();
    core.pair_client.revoke_all_input();
    assert!(core.pair_client.revision() > before_pair_rev);
    let _ = core.poll_background_updates();
    assert_eq!(core.last_pair_revision, core.pair_client.revision());
}
