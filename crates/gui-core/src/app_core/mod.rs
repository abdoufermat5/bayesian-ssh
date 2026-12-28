mod batch_recordings;
mod connections;
mod live;
mod sessions;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_parity;
mod topology;
mod vault_backup;
mod workspaces;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;

use anyhow::{Context, Result};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::Database;
use bayesian_ssh::models::{ProviderMeta, Source};
use bayesian_ssh::services::inventory::discover::{DetectedSource, SourceTestResult};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use self::topology::build_topology_from_connections;
use crate::ai_control::AiControlPlane;
use crate::bayesian::ExtendedBayesianEngine;
use crate::broadcast::BroadcastController;
use crate::credentials_live::VaultStatusSnapshot;
use crate::events::{CoreEvent, EventBus, OverlayKind, PqcBadge, ToastLevel, WorkspaceMode};
use crate::files::LocalFileBrowser;
use crate::pair_client::PairClientHandle;
use crate::pair_ops::PairOpsSession;
use crate::recorder::LiveSessionRecorder;
use crate::replay_player::ReplayPlayer;
use crate::settings_store::{self, PersistedGuiSettings};
use crate::sftp::RemoteSftpState;
use crate::terminal::SessionManager;
use crate::theme::{GpuEffectsConfig, ThemeId, ThemePalette};
use crate::topology::TopologyGraph;
use crate::transports_live::ExternalTransportRegistry;
use crate::trust_live::TrustWorkbenchState;
use crate::tunnels_live::LiveTunnelManager;
use crate::update_live::{LiveUpdater, UpdateStateSnapshot};

pub(super) type PendingPqcResult = Arc<Mutex<Option<(PqcReadinessSummary, Vec<(Uuid, PqcBadge)>)>>>;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConnectionInput {
    pub name: String,
    pub host: String,
    pub user: String,
    pub port: u16,
    pub key_path: Option<String>,
    pub bastion: Option<String>,
    pub bastion_user: Option<String>,
    pub tags: Vec<String>,
    pub forward_agent: bool,
    pub use_kerberos: bool,
    pub jump_via_hypervisor: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchHostOutput {
    pub host_name: String,
    pub success: bool,
    pub output: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionHistoryItem {
    pub id: Uuid,
    pub host: String,
    pub started_at: String,
    pub duration_secs: u64,
    pub exit_code: Option<i32>,
    pub recording_path: Option<PathBuf>,
}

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
    #[serde(default)]
    pub bastion: Option<String>,
    #[serde(default)]
    pub source_id: Option<Uuid>,
    #[serde(default)]
    pub source_name: Option<String>,
    #[serde(default)]
    pub console_uri: Option<String>,
    #[serde(default)]
    pub has_ssh_host: bool,
    #[serde(default)]
    pub provider_meta: Option<ProviderMeta>,
    #[serde(default)]
    pub local_overrides: Vec<String>,
    #[serde(default)]
    pub stale: bool,
}

/// Summary row for an inventory source with host counts and live sync status.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceSummaryItem {
    pub source: Source,
    pub host_count: usize,
    pub stale_count: usize,
    pub syncing: bool,
    pub refresh_interval_secs: u64,
}

/// Asynchronous completion messages emitted by background source operations.
#[derive(Debug, Clone)]
pub enum SourceAsyncUpdate {
    SyncFinished {
        source_id: Uuid,
        source_name: String,
        result: Result<String, String>,
    },
    TestFinished {
        result: SourceTestResult,
    },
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
    #[serde(default)]
    pub cast_path: Option<PathBuf>,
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

/// Summary of an isolated Bayesian SSH environment/workspace stored under `environments/<name>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSummary {
    pub name: String,
    pub host_count: usize,
    pub is_active: bool,
}

/// Captures in-flight operations that could be affected when switching workspaces.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceSwitchImpact {
    pub active_broadcast: bool,
    pub active_pair_ops: bool,
    pub pending_ai_proposals: usize,
    pub active_remote_sessions: usize,
    pub active_tunnels: usize,
}

impl WorkspaceSwitchImpact {
    /// Returns `true` when switching should pause for explicit user confirmation.
    pub fn requires_confirmation(&self) -> bool {
        self.active_broadcast || self.active_pair_ops || self.pending_ai_proposals > 0
    }

    /// Human-readable bullet lines explaining what switching will disarm or clear.
    pub fn summary_reasons(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.active_broadcast {
            out.push("Multi-pane Broadcast will stop and re-lock prod targets".to_string());
        }
        if self.active_pair_ops {
            out.push("Pair Ops co-pilot write input will be revoked".to_string());
        }
        if self.pending_ai_proposals > 0 {
            out.push(format!(
                "{} pending AI Jail proposal(s) from this workspace will be cleared",
                self.pending_ai_proposals
            ));
        }
        if self.active_remote_sessions > 0 {
            out.push(format!(
                "{} live SSH session(s) stay open in background, tagged with their origin workspace",
                self.active_remote_sessions
            ));
        }
        out
    }
}

pub struct AppCore {
    pub bus: EventBus,
    pub theme: ThemeId,
    pub effects: GpuEffectsConfig,
    pub settings: PersistedGuiSettings,
    pub mode: WorkspaceMode,
    pub overlay: OverlayKind,
    pub active_workspace: String,
    pub workspaces: Vec<WorkspaceSummary>,
    pub sessions: SessionManager,
    pub topology: TopologyGraph,
    pub broadcast: BroadcastController,
    pub bayesian: ExtendedBayesianEngine,
    pub pair_ops: PairOpsSession,
    pub pair_client: PairClientHandle,
    pub local_files: LocalFileBrowser,
    pub remote_sftp: RemoteSftpState,
    pub live_tunnels: LiveTunnelManager,
    pub transports: ExternalTransportRegistry,
    pub trust: TrustWorkbenchState,
    pub replay_player: ReplayPlayer,
    pub fleet: Vec<FleetItem>,
    pub pqc_summary: PqcReadinessSummary,
    pub ai_proposals: Vec<AiProposalItem>,
    pub ai_control: AiControlPlane,
    pub replays: Vec<ReplayEntry>,
    pub tunnels: Vec<TunnelEntry>,
    pub snippets: Vec<SnippetEntry>,
    pub local_ssh_keys: Vec<(String, String)>,
    pub vault_status: VaultStatusSnapshot,
    pub updater: LiveUpdater,
    pub update_state: UpdateStateSnapshot,
    pub recorder: LiveSessionRecorder,
    pub last_batch_results: Vec<BatchHostOutput>,
    pub session_history: Vec<SessionHistoryItem>,
    pub source_syncing: HashSet<Uuid>,
    pub last_source_test: Option<SourceTestResult>,
    pub detected_sources: Vec<DetectedSource>,
    pub source_summaries: Vec<SourceSummaryItem>,
    pub(super) active_session: Option<Uuid>,
    pub(super) broadcast_active: bool,
    pub(super) pending_pqc_result: PendingPqcResult,
    pub(super) source_tx: mpsc::Sender<SourceAsyncUpdate>,
    pub(super) source_rx: Mutex<mpsc::Receiver<SourceAsyncUpdate>>,
    pub(super) last_auto_refresh_check: Instant,
}

impl AppCore {
    pub fn bootstrap() -> Self {
        let t_total = std::time::Instant::now();
        let bus = EventBus::new();
        let settings = settings_store::load();
        let theme = settings.theme;
        let effects = settings.effects.clone();
        let sessions = SessionManager::new(bus.clone());
        sessions.set_scrollback_lines(settings.terminal.scrollback_lines);
        let recorder = LiveSessionRecorder::new();
        sessions.set_recorder(recorder.clone());
        let remote_sftp = RemoteSftpState::new(bus.clone());
        let live_tunnels = LiveTunnelManager::new(bus.clone());
        let transports = ExternalTransportRegistry::with_bus(bus.clone());
        let pair_client = PairClientHandle::new(bus.clone());
        let trust = TrustWorkbenchState::new(bus.clone());
        let updater = LiveUpdater::new(bus.clone());
        let update_state = LiveUpdater::hydrate_initial(settings.update_channel);
        let active_workspace = AppConfig::active_env();
        transports.set_workspace(active_workspace.clone());
        let (source_tx, source_rx) = mpsc::channel();
        let t_ai = std::time::Instant::now();
        let ai_control = AiControlPlane::start(&active_workspace, bus.clone());
        let ai_ms = t_ai.elapsed().as_secs_f64() * 1000.0;

        let mut core = Self {
            bus,
            theme,
            effects,
            settings,
            mode: WorkspaceMode::Focus,
            overlay: OverlayKind::None,
            active_workspace,
            workspaces: Vec::new(),
            sessions,
            topology: build_topology_from_connections(&[], &[], None),
            broadcast: BroadcastController::new(),
            bayesian: ExtendedBayesianEngine::new(),
            pair_ops: PairOpsSession::default(),
            pair_client,
            local_files: LocalFileBrowser::new(),
            remote_sftp,
            live_tunnels,
            transports,
            trust,
            replay_player: ReplayPlayer::new(),
            fleet: Vec::new(),
            pqc_summary: compute_pqc_summary(&[]),
            ai_proposals: Vec::new(),
            ai_control,
            replays: Vec::new(),
            tunnels: Vec::new(),
            snippets: Vec::new(),
            local_ssh_keys: Vec::new(),
            vault_status: VaultStatusSnapshot::default(),
            updater,
            update_state,
            recorder,
            last_batch_results: Vec::new(),
            session_history: Vec::new(),
            source_syncing: HashSet::new(),
            last_source_test: None,
            detected_sources: Vec::new(),
            source_summaries: Vec::new(),
            active_session: None,
            broadcast_active: false,
            pending_pqc_result: Arc::new(Mutex::new(None)),
            source_tx,
            source_rx: Mutex::new(source_rx),
            last_auto_refresh_check: Instant::now(),
        };

        let t_db = std::time::Instant::now();
        core.reload_from_db();
        let db_ms = t_db.elapsed().as_secs_f64() * 1000.0;
        let t_ws = std::time::Instant::now();
        core.refresh_workspaces();
        let ws_ms = t_ws.elapsed().as_secs_f64() * 1000.0;
        let t_keys = std::time::Instant::now();
        core.refresh_local_ssh_keys();
        let keys_ms = t_keys.elapsed().as_secs_f64() * 1000.0;
        if LiveUpdater::should_auto_check(
            core.settings.update_channel,
            core.settings.auto_check_updates,
        ) {
            core.updater
                .check_async(core.settings.update_channel, false, true);
        }
        tracing::debug!(
            target: "bssh_perf",
            total_ms = format_args!("{:.2}", t_total.elapsed().as_secs_f64() * 1000.0),
            ai_control_ms = format_args!("{ai_ms:.2}"),
            reload_db_ms = format_args!("{db_ms:.2}"),
            workspaces_ms = format_args!("{ws_ms:.2}"),
            ssh_keys_ms = format_args!("{keys_ms:.2}"),
            "AppCore::bootstrap"
        );
        core
    }

    pub(super) fn open_active_db(&self) -> Result<Database> {
        let config = AppConfig::load(Some(self.active_workspace.clone()))
            .context("failed to load bssh config")?;
        Database::new(&config).context("failed to open bssh SQLite database")
    }

    /// Re-scans `~/.ssh/*.pub` and updates the cached `local_ssh_keys` inventory.
    pub fn refresh_local_ssh_keys(&mut self) {
        self.local_ssh_keys = self.list_local_ssh_keys();
    }

    pub fn list_local_ssh_keys(&self) -> Vec<(String, String)> {
        let Some(ssh_dir) = dirs::home_dir().map(|h| h.join(".ssh")) else {
            return Vec::new();
        };
        scan_ssh_pub_keys_in_dir(&ssh_dir)
    }

    pub fn palette(&self) -> ThemePalette {
        self.theme.palette()
    }

    pub fn set_theme(&mut self, theme: ThemeId) {
        self.theme = theme;
        self.effects.aurora_opacity = theme.palette().aurora_opacity;
        self.settings.theme = theme;
        self.settings.effects.aurora_opacity = self.effects.aurora_opacity;
        self.bus.emit(CoreEvent::ThemeChanged(theme));
    }

    pub fn set_mode(&mut self, mode: WorkspaceMode) {
        self.mode = mode;
        if mode == WorkspaceMode::Trust {
            self.trust.refresh_auth_status();
            self.trust.refresh_teams_status();
        }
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

    pub fn is_broadcast_active(&self) -> bool {
        self.broadcast_active
    }

    pub fn set_broadcast_active(&mut self, active: bool) {
        self.broadcast_active = active;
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
}

pub(super) fn scan_ssh_pub_keys_in_dir(ssh_dir: &Path) -> Vec<(String, String)> {
    let Ok(read_dir) = std::fs::read_dir(ssh_dir) else {
        return Vec::new();
    };
    let mut keys = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("pub") || !path.is_file() {
            continue;
        }
        let filename = entry.file_name().to_string_lossy().into_owned();
        let key_type = std::fs::read_to_string(&path)
            .ok()
            .and_then(|content| {
                content
                    .lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty() && !line.starts_with('#'))
                    .and_then(|line| line.split_whitespace().next())
                    .map(ToOwned::to_owned)
            })
            .unwrap_or_else(|| "unknown".to_string());
        keys.push((filename, key_type));
    }
    keys.sort_by(|a, b| a.0.cmp(&b.0));
    keys
}

pub(super) fn compute_pqc_summary(fleet: &[FleetItem]) -> PqcReadinessSummary {
    let total_hosts = fleet.len();
    let pq_hosts = fleet.iter().filter(|h| h.pqc.is_pq()).count();
    let classical_hosts = fleet
        .iter()
        .filter(|h| matches!(h.pqc, PqcBadge::Classical { .. }))
        .count();
    let readiness_percent = if total_hosts == 0 {
        0.0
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
