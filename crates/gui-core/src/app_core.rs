use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::Database;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::bayesian::ExtendedBayesianEngine;
use crate::broadcast::BroadcastController;
use crate::events::{CoreEvent, EventBus, OverlayKind, PqcBadge, ToastLevel, WorkspaceMode};
use crate::pair_ops::PairOpsSession;
use crate::terminal::SessionManager;
use crate::theme::{GpuEffectsConfig, ThemeId, ThemePalette};
use crate::topology::TopologyGraph;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FleetItem {
    pub id: Uuid,
    pub name: String,
    pub host_uri: String,
    pub source_kind: String,
    pub pqc: PqcBadge,
    pub online: bool,
    pub latency_ms: Option<u32>,
    pub tags: Vec<String>,
    pub is_prod: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PqcReadinessSummary {
    pub readiness_percent: f32,
    pub pq_hosts: usize,
    pub classical_hosts: usize,
    pub total_hosts: usize,
    pub remediation_targets: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiProposalItem {
    pub id: Uuid,
    pub host: String,
    pub command: String,
    pub reason: String,
    pub diff_preview: String,
    pub risk_level: String,
    pub approved: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayEntry {
    pub id: Uuid,
    pub host: String,
    pub recorded_at: String,
    pub duration_secs: u64,
    pub pqc_signed: bool,
    pub preview_lines: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunnelEntry {
    pub id: Uuid,
    pub name: String,
    pub spec: String,
    pub host: String,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetEntry {
    pub id: Uuid,
    pub name: String,
    pub command: String,
    pub risk: String,
    pub tags: Vec<String>,
}

pub struct AppCore {
    pub bus: EventBus,
    pub theme: ThemeId,
    pub effects: GpuEffectsConfig,
    pub mode: WorkspaceMode,
    pub overlay: OverlayKind,
    pub sessions: SessionManager,
    pub topology: TopologyGraph,
    pub broadcast: BroadcastController,
    pub bayesian: ExtendedBayesianEngine,
    pub pair_ops: PairOpsSession,
    pub fleet: Vec<FleetItem>,
    pub pqc_summary: PqcReadinessSummary,
    pub ai_proposals: Vec<AiProposalItem>,
    pub replays: Vec<ReplayEntry>,
    pub tunnels: Vec<TunnelEntry>,
    pub snippets: Vec<SnippetEntry>,
    active_session: Option<Uuid>,
}

impl AppCore {
    pub fn bootstrap() -> Self {
        let bus = EventBus::new();
        let sessions = SessionManager::new(bus.clone());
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
            concat!(
                "\x1b]7;file://prod-db-01/var/lib/postgresql\x07",
                "bssh mux v3.0.0-alpha.1 | PQC mlkem768x25519-sha256 | route: local -> bastion-eu -> prod-db-01\r\n",
                "PostgreSQL 16.4 primary · WAL lag 0.02ms · 14 active backends\r\n",
                "pg@prod-db-01:/var/lib/postgresql$ "
            ),
        );
        let bastion_session = sessions.open_virtual_session(
            "bastion-eu".to_string(),
            "ssh://ops@bastion-eu.internal:22".to_string(),
            pq_hybrid.clone(),
            false,
            100,
            28,
            concat!(
                "\x1b]7;file://bastion-eu/etc/ssh\x07",
                "bssh mux v3.0.0-alpha.1 | PQC mlkem768x25519-sha256 | direct edge jump host\r\n",
                "OpenSSH 9.9p1 · 6 active mux channels · load 0.18\r\n",
                "ops@bastion-eu:/etc/ssh$ "
            ),
        );
        let k8s_session = sessions.open_virtual_session(
            "k8s/gateway".to_string(),
            "k8s://prod/gateway".to_string(),
            pq_hybrid.clone(),
            true,
            100,
            28,
            concat!(
                "\x1b]7;file://k8s-gateway/app\x07",
                "k8s exec pod/gateway-7d9c4b (ns: prod) | PQC relay verified\r\n",
                "Envoy 1.31 ready · p99 11.4ms · 0 restarts\r\n",
                "app@gateway:/app$ "
            ),
        );

        let mut broadcast = BroadcastController::new();
        broadcast.add_target(bastion_session, "bastion-eu", false);
        broadcast.add_target(db_session, "prod-db-01", true);
        broadcast.add_target(k8s_session, "k8s/gateway", true);

        let mut pair_ops = PairOpsSession::default();
        let peer_id = Uuid::new_v4();
        pair_ops.add_peer(peer_id, "sre-standby", true);

        let mut fleet = seed_fleet(pq_hybrid, classical);
        merge_database_connections(&mut fleet);
        let pqc_summary = compute_pqc_summary(&fleet);

        let ai_proposals = vec![
            AiProposalItem {
                id: Uuid::new_v4(),
                host: "prod-db-01".into(),
                command: "ALTER SYSTEM SET max_wal_size = '4GB'; SELECT pg_reload_conf();".into(),
                reason: "Checkpoint spikes detected during bulk ingest window".into(),
                diff_preview: "- max_wal_size = 1GB\n+ max_wal_size = 4GB".into(),
                risk_level: "medium".into(),
                approved: None,
            },
            AiProposalItem {
                id: Uuid::new_v4(),
                host: "pve-lxc-104".into(),
                command: "sed -i 's/curve25519/mlkem768x25519/' /etc/ssh/sshd_config && sshd -t"
                    .into(),
                reason: "Upgrade classical SSH host to hybrid post-quantum KEX".into(),
                diff_preview:
                    "- KexAlgorithms curve25519-sha256\n+ KexAlgorithms mlkem768x25519-sha256"
                        .into(),
                risk_level: "low".into(),
                approved: None,
            },
        ];

        let replays = vec![
            ReplayEntry {
                id: Uuid::new_v4(),
                host: "prod-db-01".into(),
                recorded_at: "2026-12-26 22:14 UTC".into(),
                duration_secs: 412,
                pqc_signed: true,
                preview_lines: vec![
                    "$ pg_stat_activity --watch".into(),
                    "idle_in_transaction: 0 | active: 14".into(),
                    "$ VACUUM (ANALYZE) events;".into(),
                ],
            },
            ReplayEntry {
                id: Uuid::new_v4(),
                host: "bastion-eu".into(),
                recorded_at: "2026-12-26 18:02 UTC".into(),
                duration_secs: 185,
                pqc_signed: true,
                preview_lines: vec![
                    "$ sshd -T | grep kexalgorithms".into(),
                    "kexalgorithms mlkem768x25519-sha256".into(),
                ],
            },
        ];

        let tunnels = vec![
            TunnelEntry {
                id: Uuid::new_v4(),
                name: "Postgres Primary".into(),
                spec: "-L 5432:127.0.0.1:5432".into(),
                host: "prod-db-01".into(),
                active: true,
            },
            TunnelEntry {
                id: Uuid::new_v4(),
                name: "EU SOCKS5".into(),
                spec: "-D 1080".into(),
                host: "bastion-eu".into(),
                active: false,
            },
            TunnelEntry {
                id: Uuid::new_v4(),
                name: "K8s Gateway".into(),
                spec: "-L 8443:127.0.0.1:443".into(),
                host: "k8s/gateway".into(),
                active: true,
            },
        ];

        let snippets = vec![
            SnippetEntry {
                id: Uuid::new_v4(),
                name: "Active Postgres Queries".into(),
                command: "psql -c \"SELECT pid, state, query FROM pg_stat_activity WHERE state != 'idle';\"".into(),
                risk: "safe".into(),
                tags: vec!["postgres".into(), "readonly".into()],
            },
            SnippetEntry {
                id: Uuid::new_v4(),
                name: "Audit SSH KEX".into(),
                command: "sshd -T | grep -i kexalgorithms".into(),
                risk: "safe".into(),
                tags: vec!["pqc".into(), "security".into()],
            },
            SnippetEntry {
                id: Uuid::new_v4(),
                name: "Restart Edge Gateway".into(),
                command: "kubectl rollout restart deploy/gateway -n prod".into(),
                risk: "elevated".into(),
                tags: vec!["k8s".into(), "prod".into()],
            },
        ];

        Self {
            bus,
            theme: ThemeId::default(),
            effects: GpuEffectsConfig::default(),
            mode: WorkspaceMode::default(),
            overlay: OverlayKind::None,
            sessions,
            topology,
            broadcast,
            bayesian,
            pair_ops,
            fleet,
            pqc_summary,
            ai_proposals,
            replays,
            tunnels,
            snippets,
            active_session: Some(db_session),
        }
    }

    pub fn palette(&self) -> ThemePalette {
        self.theme.palette()
    }

    pub fn set_theme(&mut self, theme: ThemeId) {
        self.theme = theme;
        self.effects.aurora_opacity = theme.palette().aurora_opacity;
        self.bus.emit(CoreEvent::ThemeChanged(theme));
    }

    pub fn set_mode(&mut self, mode: WorkspaceMode) {
        self.mode = mode;
        self.bus.emit(CoreEvent::ModeChanged(mode));
    }

    pub fn set_overlay(&mut self, overlay: OverlayKind) {
        self.overlay = overlay;
    }

    pub fn active_session_id(&self) -> Option<Uuid> {
        self.active_session
    }

    pub fn set_active_session(&mut self, id: Uuid) {
        self.active_session = Some(id);
    }

    pub fn spotlight_filter(&self, query: &str, pq_only: bool) -> Vec<FleetItem> {
        let q = query.trim().to_ascii_lowercase();
        self.fleet
            .iter()
            .filter(|item| !pq_only || item.pqc.is_pq())
            .filter(|item| {
                if q.is_empty() {
                    return true;
                }
                item.name.to_ascii_lowercase().contains(&q)
                    || item.host_uri.to_ascii_lowercase().contains(&q)
                    || item.source_kind.to_ascii_lowercase().contains(&q)
                    || item
                        .tags
                        .iter()
                        .any(|t| t.to_ascii_lowercase().contains(&q))
            })
            .cloned()
            .collect()
    }

    pub fn approve_ai_proposal(&mut self, id: Uuid, approve: bool) {
        if let Some(proposal) = self.ai_proposals.iter_mut().find(|p| p.id == id) {
            proposal.approved = Some(approve);
            let msg = if approve {
                format!("Approved AI proposal for {}", proposal.host)
            } else {
                format!("Rejected AI proposal for {}", proposal.host)
            };
            self.bus.emit(CoreEvent::Toast {
                level: if approve {
                    ToastLevel::Success
                } else {
                    ToastLevel::Info
                },
                message: msg,
            });
        }
    }

    pub fn toggle_tunnel(&mut self, id: Uuid) {
        if let Some(tunnel) = self.tunnels.iter_mut().find(|t| t.id == id) {
            tunnel.active = !tunnel.active;
            let state_label = if tunnel.active { "started" } else { "stopped" };
            self.bus.emit(CoreEvent::Toast {
                level: ToastLevel::Info,
                message: format!("Tunnel '{}' {state_label}", tunnel.name),
            });
        }
    }
}

fn seed_fleet(pq_hybrid: PqcBadge, classical: PqcBadge) -> Vec<FleetItem> {
    vec![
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
        },
    ]
}

fn merge_database_connections(fleet: &mut Vec<FleetItem>) {
    let Ok(config) = AppConfig::load(None) else {
        return;
    };
    let Ok(db) = Database::new(&config) else {
        return;
    };
    let Ok(connections) = db.list_connections(None, false) else {
        return;
    };

    for conn in connections {
        if fleet.iter().any(|item| item.name == conn.name) {
            continue;
        }
        let is_prod = conn
            .tags
            .iter()
            .any(|t| t.eq_ignore_ascii_case("prod") || t.eq_ignore_ascii_case("production"));
        let uri = format!("ssh://{}@{}:{}", conn.user, conn.host, conn.port);
        fleet.push(FleetItem {
            id: conn.id,
            name: conn.name,
            host_uri: uri,
            source_kind: "Saved DB".into(),
            pqc: PqcBadge::Unknown,
            online: conn.stale_since.is_none(),
            latency_ms: None,
            tags: conn.tags,
            is_prod,
        });
    }
}

fn compute_pqc_summary(fleet: &[FleetItem]) -> PqcReadinessSummary {
    let total_hosts = fleet.len();
    let pq_hosts = fleet.iter().filter(|h| h.pqc.is_pq()).count();
    let classical_hosts = fleet
        .iter()
        .filter(|h| matches!(h.pqc, PqcBadge::Classical { .. }))
        .count();
    let readiness_percent = if total_hosts == 0 {
        100.0
    } else {
        (pq_hosts as f32 / total_hosts as f32) * 100.0
    };
    let remediation_targets = fleet
        .iter()
        .filter(|h| !h.pqc.is_pq())
        .map(|h| h.name.clone())
        .collect();

    PqcReadinessSummary {
        readiness_percent,
        pq_hosts,
        classical_hosts,
        total_hosts,
        remediation_targets,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spotlight_filter_respects_query_and_pq_flag() {
        let core = AppCore::bootstrap();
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
        let mut core = AppCore::bootstrap();
        let prop_id = core.ai_proposals[0].id;
        core.approve_ai_proposal(prop_id, true);
        assert_eq!(core.ai_proposals[0].approved, Some(true));

        let tunnel_id = core.tunnels[0].id;
        let before = core.tunnels[0].active;
        core.toggle_tunnel(tunnel_id);
        assert_eq!(core.tunnels[0].active, !before);
    }
}
