use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::Database;
use bayesian_ssh::models::{Connection, Snippet, SnippetRisk, Tunnel, TunnelKind};
use bayesian_ssh::services::ai::synthesis::{
    ErrorDiagnosisRequest, ErrorDiagnosisResult, SynthesizedRunbook, diagnose_offline_heuristics,
    parse_asciicast_v2, strip_ansi_escapes, synthesize_runbook_offline,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::bayesian::ExtendedBayesianEngine;
use crate::broadcast::BroadcastController;
use crate::events::{CoreEvent, EventBus, OverlayKind, PqcBadge, ToastLevel, WorkspaceMode};
use crate::files::LocalFileBrowser;
use crate::pair_ops::PairOpsSession;
use crate::terminal::SessionManager;
use crate::theme::{GpuEffectsConfig, ThemeId, ThemePalette};
use crate::topology::{EdgeKind, NodeKind, TopologyGraph, TopologyNode};

const MAX_CAST_PREVIEW_BYTES: u64 = 128 * 1024;
const MAX_CAST_PREVIEW_LINES: usize = 12;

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
    pub local_files: LocalFileBrowser,
    pub fleet: Vec<FleetItem>,
    pub pqc_summary: PqcReadinessSummary,
    pub ai_proposals: Vec<AiProposalItem>,
    pub replays: Vec<ReplayEntry>,
    pub tunnels: Vec<TunnelEntry>,
    pub snippets: Vec<SnippetEntry>,
    active_session: Option<Uuid>,
    broadcast_active: bool,
}

impl AppCore {
    pub fn bootstrap() -> Self {
        let bus = EventBus::new();
        let sessions = SessionManager::new(bus.clone());
        let mut core = Self {
            bus,
            theme: ThemeId::default(),
            effects: GpuEffectsConfig::default(),
            mode: WorkspaceMode::Focus,
            overlay: OverlayKind::None,
            sessions,
            topology: build_topology_from_connections(&[], &[]),
            broadcast: BroadcastController::new(),
            bayesian: ExtendedBayesianEngine::new(),
            pair_ops: PairOpsSession::default(),
            local_files: LocalFileBrowser::new(),
            fleet: Vec::new(),
            pqc_summary: compute_pqc_summary(&[]),
            ai_proposals: Vec::new(),
            replays: Vec::new(),
            tunnels: Vec::new(),
            snippets: Vec::new(),
            active_session: None,
            broadcast_active: false,
        };
        core.reload_from_db();
        core
    }

    pub fn reload_from_db(&mut self) {
        let Ok(db) = open_db() else {
            self.fleet.clear();
            self.tunnels.clear();
            self.snippets.clear();
            self.replays.clear();
            self.bayesian = ExtendedBayesianEngine::new();
            self.topology = build_topology_from_connections(&[], &[]);
            self.pqc_summary = compute_pqc_summary(&self.fleet);
            return;
        };

        let connections = db.list_connections(None, false).unwrap_or_default();
        let mut conn_name_by_id = HashMap::with_capacity(connections.len());
        let mut conn_uri_by_name = HashMap::with_capacity(connections.len());
        let mut fleet = Vec::with_capacity(connections.len());

        for conn in &connections {
            let item = connection_to_fleet_item(conn);
            conn_name_by_id.insert(conn.id, conn.name.clone());
            conn_uri_by_name.insert(conn.name.clone(), item.host_uri.clone());
            fleet.push(item);
        }

        let prev_active_tunnels: HashSet<Uuid> = self
            .tunnels
            .iter()
            .filter(|t| t.active)
            .map(|t| t.id)
            .collect();
        let db_tunnels = db.list_tunnels().unwrap_or_default();
        let tunnels = db_tunnels
            .iter()
            .map(|t| TunnelEntry {
                id: t.id,
                name: t.name.clone(),
                spec: format_tunnel_spec(t),
                host: conn_name_by_id
                    .get(&t.connection_id)
                    .cloned()
                    .unwrap_or_else(|| t.connection_id.to_string()),
                active: prev_active_tunnels.contains(&t.id),
            })
            .collect();

        let snippets = db
            .list_snippets()
            .unwrap_or_default()
            .into_iter()
            .map(|s| SnippetEntry {
                id: s.id,
                name: s.name,
                command: s.body,
                risk: s.risk.as_str().to_string(),
                tags: s.tags,
            })
            .collect();

        let history = db
            .session_history(None, 50, None, false)
            .unwrap_or_default();
        let mut bayesian = ExtendedBayesianEngine::new();
        let mut replays = Vec::new();
        for entry in history {
            let uri = conn_uri_by_name
                .get(&entry.connection_name)
                .map(String::as_str)
                .unwrap_or("");
            bayesian.observe_session(&entry.connection_name, uri, None, None, None);

            if let Some(recording_path) = entry.recording_path {
                let rec_path = Path::new(&recording_path);
                let preview_lines = read_cast_preview_lines(rec_path, MAX_CAST_PREVIEW_LINES);
                let pqc_signed = Path::new(&format!("{recording_path}.sig")).exists();
                let duration_secs = entry
                    .duration
                    .map(|d| d.num_seconds().max(0) as u64)
                    .unwrap_or(0);
                replays.push(ReplayEntry {
                    id: Uuid::parse_str(&entry.session_id).unwrap_or_else(|_| Uuid::new_v4()),
                    host: entry.connection_name,
                    recorded_at: entry.started_at.format("%Y-%m-%d %H:%M UTC").to_string(),
                    duration_secs,
                    pqc_signed,
                    preview_lines,
                });
            }
        }

        self.topology = build_topology_from_connections(&connections, &db_tunnels);
        self.fleet = fleet;
        self.pqc_summary = compute_pqc_summary(&self.fleet);
        self.tunnels = tunnels;
        self.snippets = snippets;
        self.replays = replays;
        self.bayesian = bayesian;
    }

    pub fn create_connection(
        &mut self,
        name: String,
        host: String,
        user: String,
        port: u16,
        bastion: Option<String>,
        tags: Vec<String>,
    ) -> Result<FleetItem> {
        let name = name.trim().to_string();
        let host = host.trim().to_string();
        if name.is_empty() {
            bail!("connection name cannot be empty");
        }
        if host.is_empty() {
            bail!("connection host cannot be empty");
        }
        let user = {
            let trimmed = user.trim();
            if trimmed.is_empty() {
                std::env::var("USER")
                    .or_else(|_| std::env::var("USERNAME"))
                    .unwrap_or_else(|_| "root".to_string())
            } else {
                trimmed.to_string()
            }
        };
        let effective_port = if port == 0 { 22 } else { port };

        let mut conn = Connection::new(name, host, user, effective_port);
        conn.bastion = bastion
            .map(|b| b.trim().to_string())
            .filter(|b| !b.is_empty());
        conn.tags = tags
            .into_iter()
            .filter_map(|t| Connection::normalize_tag(&t))
            .collect();

        let db = open_db()?;
        db.add_connection(&conn)?;
        self.reload_from_db();

        Ok(self
            .fleet
            .iter()
            .find(|item| item.id == conn.id)
            .cloned()
            .unwrap_or_else(|| connection_to_fleet_item(&conn)))
    }

    pub fn delete_connection(&mut self, id: Uuid) -> Result<bool> {
        let db = open_db()?;
        let removed = db.remove_connection(&id.to_string())?;
        self.reload_from_db();
        Ok(removed)
    }

    pub fn create_snippet(
        &mut self,
        name: String,
        command: String,
        tags: Vec<String>,
    ) -> Result<()> {
        let name = name.trim().to_string();
        let command = command.trim().to_string();
        if name.is_empty() {
            bail!("snippet name cannot be empty");
        }
        if command.is_empty() {
            bail!("snippet command cannot be empty");
        }
        let cleaned_tags = tags
            .into_iter()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();

        let snippet = Snippet::new(
            name,
            command,
            None,
            Vec::new(),
            cleaned_tags,
            SnippetRisk::Readonly,
        );
        let db = open_db()?;
        db.add_snippet(&snippet)?;
        self.reload_from_db();
        Ok(())
    }

    pub fn delete_snippet(&mut self, id: Uuid) -> Result<()> {
        let db = open_db()?;
        let _ = db.remove_snippet(&id.to_string())?;
        self.reload_from_db();
        Ok(())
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

    pub fn is_broadcast_active(&self) -> bool {
        self.broadcast_active
    }

    pub fn set_broadcast_active(&mut self, active: bool) {
        self.broadcast_active = active;
    }

    /// Spawns a real interactive local PTY shell, focuses it, and switches to Terminal mode.
    pub fn spawn_local_shell(&mut self, title: impl Into<String>) -> Result<Uuid> {
        let id = self.sessions.open_local_shell(title.into(), 120, 34)?;
        self.active_session = Some(id);
        self.set_mode(WorkspaceMode::Focus);
        Ok(id)
    }

    /// Closes a terminal session and refocuses the next remaining session if any.
    pub fn close_session_and_refocus(&mut self, id: Uuid) {
        self.sessions.close_session(id);
        if self.active_session == Some(id) {
            self.active_session = self.sessions.list_sessions().first().map(|s| s.id);
        }
    }

    /// Connects to a fleet host: spawns a real `ssh` PTY for `ssh://` targets, or focuses/creates
    /// a session tab for hypervisor/container/cloud targets.
    pub fn connect_fleet_item(&mut self, fleet_id: Uuid) -> Result<Uuid> {
        let Some(item) = self.fleet.iter().find(|f| f.id == fleet_id).cloned() else {
            bail!("fleet host not found");
        };

        if let Some(existing) = self
            .sessions
            .list_sessions()
            .into_iter()
            .find(|s| s.host_uri == item.host_uri)
        {
            self.active_session = Some(existing.id);
            self.set_mode(WorkspaceMode::Focus);
            return Ok(existing.id);
        }

        if let Some(rest) = item.host_uri.strip_prefix("ssh://") {
            let (dest, port) = match rest.rsplit_once(':') {
                Some((host_part, port_str)) if port_str.parse::<u16>().is_ok() => {
                    (host_part, port_str.parse::<u16>().ok())
                }
                _ => (rest, None),
            };
            let id = self.sessions.open_ssh_session(
                item.name.clone(),
                item.host_uri.clone(),
                dest,
                port,
                item.pqc.clone(),
                item.is_prod,
                120,
                34,
            )?;
            self.active_session = Some(id);
            self.set_mode(WorkspaceMode::Focus);
            return Ok(id);
        }

        let banner = format!(
            "bssh target: {} ({})\r\nroute: {} · status: ready\r\n",
            item.name, item.source_kind, item.host_uri
        );
        let id = self.sessions.open_virtual_session(
            item.name,
            item.host_uri,
            item.pqc,
            item.is_prod,
            120,
            34,
            &banner,
        );
        self.active_session = Some(id);
        self.set_mode(WorkspaceMode::Focus);
        Ok(id)
    }

    /// Sends raw terminal input bytes either to all unlocked broadcast targets
    /// (when broadcast mode is active) or to the active session. Returns target count.
    pub fn send_input_active(&mut self, bytes: &[u8]) -> usize {
        if bytes.is_empty() {
            return 0;
        }
        if self.broadcast_active {
            let mut sent = 0usize;
            for target_id in self.broadcast.dispatchable_targets() {
                if self.sessions.write_input(target_id, bytes).is_ok() {
                    sent += 1;
                }
            }
            sent
        } else if let Some(active_id) = self.active_session {
            usize::from(self.sessions.write_input(active_id, bytes).is_ok())
        } else {
            0
        }
    }

    /// Diagnoses the session's last OSC 133 error block (or falls back to any session's
    /// latest error block) using offline heuristics with mandatory secret redaction.
    pub fn diagnose_last_error(&self, session_id: Uuid) -> Option<ErrorDiagnosisResult> {
        let sessions = self.sessions.list_sessions();
        let target = sessions.iter().find(|s| s.id == session_id);
        let block = target
            .and_then(|s| s.last_error_block.clone())
            .or_else(|| sessions.iter().find_map(|s| s.last_error_block.clone()))?;
        let host_kind = target.map(|s| {
            if s.host_uri.starts_with("k8s://") {
                "kubernetes".to_string()
            } else if s.host_uri.starts_with("local://") {
                "local".to_string()
            } else {
                "ssh".to_string()
            }
        });
        let req = ErrorDiagnosisRequest {
            command: block.command,
            exit_code: block.exit_code.unwrap_or(1),
            cwd: block.cwd,
            host_os: None,
            host_kind,
            output_tail: block.output_tail,
        };
        Some(diagnose_offline_heuristics(&req, &[]))
    }

    /// Synthesizes a redacted Markdown runbook from the selected replay entry and writes it
    /// to `~/.local/share/bayesian-ssh/runbooks/<safe-slug>.md`.
    pub fn export_replay_runbook(
        &self,
        replay_idx: usize,
    ) -> Result<(PathBuf, SynthesizedRunbook)> {
        let data_dir = dirs::data_local_dir()
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .ok_or_else(|| anyhow!("unable to locate local data directory for runbook export"))?;
        let runbooks_dir = data_dir.join("bayesian-ssh").join("runbooks");
        self.export_replay_runbook_to_dir(replay_idx, &runbooks_dir)
    }

    fn export_replay_runbook_to_dir(
        &self,
        replay_idx: usize,
        runbooks_dir: &Path,
    ) -> Result<(PathBuf, SynthesizedRunbook)> {
        let entry = self
            .replays
            .get(replay_idx)
            .ok_or_else(|| anyhow!("replay index {replay_idx} out of bounds"))?;

        let header = serde_json::json!({
            "version": 2,
            "width": 100,
            "height": 28,
            "title": format!("{} ({})", entry.host, entry.recorded_at),
        });
        let mut cast_doc = format!("{header}\n");
        let mut ts = 0.2_f64;
        for line in &entry.preview_lines {
            let payload = if line.ends_with('\n') {
                line.clone()
            } else {
                format!("{line}\r\n")
            };
            let ev = serde_json::json!([ts, "o", payload]);
            cast_doc.push_str(&format!("{ev}\n"));
            ts += 0.5;
        }
        if entry.preview_lines.is_empty() {
            let ev = serde_json::json!([0.1, "o", format!("$ # replay for {}\r\n", entry.host)]);
            cast_doc.push_str(&format!("{ev}\n"));
        }

        let cast = parse_asciicast_v2(&cast_doc).context("parsing synthetic asciicast v2")?;
        let runbook = synthesize_runbook_offline(&cast, &[]);

        std::fs::create_dir_all(runbooks_dir).with_context(|| {
            format!(
                "failed to create runbooks directory {}",
                runbooks_dir.display()
            )
        })?;
        let slug = slugify_filename(&format!("{}-{}", entry.host, entry.recorded_at));
        let path = runbooks_dir.join(format!("{slug}.md"));
        std::fs::write(&path, &runbook.markdown)
            .with_context(|| format!("failed to write runbook {}", path.display()))?;

        Ok((path, runbook))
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

fn open_db() -> Result<Database> {
    let config = AppConfig::load(None).context("failed to load bssh config")?;
    Database::new(&config).context("failed to open bssh SQLite database")
}

fn connection_to_fleet_item(conn: &Connection) -> FleetItem {
    let is_prod = conn
        .tags
        .iter()
        .any(|t| t.eq_ignore_ascii_case("prod") || t.eq_ignore_ascii_case("production"));
    let source_kind = if conn.source_id.is_some() {
        "Synced".to_string()
    } else {
        "SSH".to_string()
    };
    FleetItem {
        id: conn.id,
        name: conn.name.clone(),
        host_uri: format!("ssh://{}@{}:{}", conn.user, conn.host, conn.port),
        source_kind,
        pqc: PqcBadge::Unknown,
        online: conn.stale_since.is_none(),
        latency_ms: None,
        tags: conn.tags.clone(),
        is_prod,
    }
}

fn format_tunnel_spec(tunnel: &Tunnel) -> String {
    match tunnel.kind {
        TunnelKind::Local => format!(
            "-L {}:{}:{}:{}",
            tunnel.bind_host,
            tunnel.bind_port,
            tunnel.remote_host.as_deref().unwrap_or("127.0.0.1"),
            tunnel.remote_port.unwrap_or(tunnel.bind_port),
        ),
        TunnelKind::Remote => format!(
            "-R {}:{}:{}:{}",
            tunnel.bind_host,
            tunnel.bind_port,
            tunnel.remote_host.as_deref().unwrap_or("127.0.0.1"),
            tunnel.remote_port.unwrap_or(tunnel.bind_port),
        ),
        TunnelKind::Dynamic => format!("-D {}:{}", tunnel.bind_host, tunnel.bind_port),
    }
}

fn build_topology_from_connections(
    connections: &[Connection],
    tunnels: &[Tunnel],
) -> TopologyGraph {
    let mut graph = TopologyGraph::new();
    graph.add_node(TopologyNode {
        id: "local".into(),
        label: "workstation".into(),
        uri: "local://shell".into(),
        kind: NodeKind::LocalWorkstation,
        x: 80.0,
        y: 220.0,
        pqc: PqcBadge::PostQuantum {
            algorithm: "local-pty".to_string(),
        },
        latency_ms: Some(0),
        status_online: true,
        tags: vec!["local".into()],
    });

    if connections.is_empty() {
        return graph;
    }

    // Index existing connections by name and host so bastions that are themselves
    // saved connections reuse their real node instead of duplicating.
    let mut conn_node_by_key: HashMap<String, String> = HashMap::new();
    for conn in connections {
        let node_id = conn.id.to_string();
        conn_node_by_key.insert(conn.name.clone(), node_id.clone());
        conn_node_by_key.insert(conn.host.clone(), node_id);
    }

    let mut referenced_bastions: HashSet<String> = HashSet::new();
    let mut external_bastions: Vec<String> = Vec::new();
    for conn in connections {
        if let Some(bastion) = conn
            .bastion
            .as_deref()
            .map(str::trim)
            .filter(|b| !b.is_empty())
        {
            if let Some(existing_id) = conn_node_by_key.get(bastion) {
                referenced_bastions.insert(existing_id.clone());
            } else if referenced_bastions.insert(format!("bastion:{bastion}")) {
                external_bastions.push(bastion.to_string());
            }
        }
    }

    let mut bastion_row = 0usize;
    let mut direct_row = 0usize;
    let mut behind_bastion_row = 0usize;

    for bastion in &external_bastions {
        let bastion_id = format!("bastion:{bastion}");
        graph.add_node(TopologyNode {
            id: bastion_id.clone(),
            label: bastion.clone(),
            uri: format!("ssh://{bastion}"),
            kind: NodeKind::Bastion,
            x: 300.0,
            y: 110.0 + bastion_row as f32 * 110.0,
            pqc: PqcBadge::Unknown,
            latency_ms: None,
            status_online: true,
            tags: vec!["bastion".into()],
        });
        let _ = graph.connect_nodes("local", &bastion_id, EdgeKind::JumpRoute, None);
        bastion_row += 1;
    }

    for conn in connections {
        let node_id = conn.id.to_string();
        let has_bastion = conn
            .bastion
            .as_deref()
            .map(str::trim)
            .is_some_and(|b| !b.is_empty());
        let is_bastion = referenced_bastions.contains(&node_id)
            || conn
                .tags
                .iter()
                .any(|t| t.eq_ignore_ascii_case("bastion") || t.eq_ignore_ascii_case("jump"));

        let (kind, x, y) = if is_bastion && !has_bastion {
            let y = 110.0 + bastion_row as f32 * 110.0;
            bastion_row += 1;
            (NodeKind::Bastion, 300.0, y)
        } else if has_bastion {
            let y = 110.0 + behind_bastion_row as f32 * 110.0;
            behind_bastion_row += 1;
            (NodeKind::SshHost, 580.0, y)
        } else {
            let y = 110.0 + direct_row as f32 * 110.0;
            direct_row += 1;
            (NodeKind::SshHost, 340.0, y)
        };

        graph.add_node(TopologyNode {
            id: node_id,
            label: conn.name.clone(),
            uri: format!("ssh://{}@{}:{}", conn.user, conn.host, conn.port),
            kind,
            x,
            y,
            pqc: PqcBadge::Unknown,
            latency_ms: None,
            status_online: conn.stale_since.is_none(),
            tags: conn.tags.clone(),
        });
    }

    for conn in connections {
        let target_id = conn.id.to_string();
        let parent_id = conn
            .bastion
            .as_deref()
            .map(str::trim)
            .filter(|b| !b.is_empty())
            .map(|b| {
                conn_node_by_key
                    .get(b)
                    .cloned()
                    .unwrap_or_else(|| format!("bastion:{b}"))
            })
            .unwrap_or_else(|| "local".to_string());
        let _ = graph.connect_nodes(&parent_id, &target_id, EdgeKind::JumpRoute, None);
    }

    for tunnel in tunnels {
        let target_id = tunnel.connection_id.to_string();
        let edge_kind = match tunnel.kind {
            TunnelKind::Local => EdgeKind::LocalTunnel,
            TunnelKind::Remote => EdgeKind::RemoteTunnel,
            TunnelKind::Dynamic => EdgeKind::SocksProxy,
        };
        let _ = graph.connect_nodes(
            "local",
            &target_id,
            edge_kind,
            Some(format_tunnel_spec(tunnel)),
        );
    }

    graph
}

fn read_cast_preview_lines(path: &Path, max_lines: usize) -> Vec<String> {
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let mut raw = String::new();
    if file
        .take(MAX_CAST_PREVIEW_BYTES)
        .read_to_string(&mut raw)
        .is_err()
    {
        return Vec::new();
    }

    let mut preview = Vec::new();
    for line in raw.lines().skip(1) {
        if preview.len() >= max_lines {
            break;
        }
        let Ok(val) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let Some(items) = val.as_array() else {
            continue;
        };
        if items.len() != 3 || items[1].as_str() != Some("o") {
            continue;
        }
        let Some(data) = items[2].as_str() else {
            continue;
        };
        let stripped = strip_ansi_escapes(data);
        for chunk in stripped.lines() {
            let trimmed = chunk.trim();
            if trimmed.is_empty() {
                continue;
            }
            preview.push(trimmed.to_string());
            if preview.len() >= max_lines {
                break;
            }
        }
    }
    preview
}

fn scan_ssh_pub_keys_in_dir(ssh_dir: &Path) -> Vec<(String, String)> {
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

fn compute_pqc_summary(fleet: &[FleetItem]) -> PqcReadinessSummary {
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

fn slugify_filename(raw: &str) -> String {
    let mut slug = String::with_capacity(raw.len());
    let mut last_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        "replay".to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl AppCore {
        fn with_test_fixtures() -> Self {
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
                bus,
                theme: ThemeId::default(),
                effects: GpuEffectsConfig::default(),
                mode: WorkspaceMode::Focus,
                overlay: OverlayKind::None,
                sessions,
                topology,
                broadcast,
                bayesian,
                pair_ops: PairOpsSession::default(),
                local_files: LocalFileBrowser::new(),
                fleet,
                pqc_summary,
                ai_proposals,
                replays: Vec::new(),
                tunnels,
                snippets: Vec::new(),
                active_session: Some(db_session),
                broadcast_active: false,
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

        // Broadcast enabled with prod locked should hit only unlocked target (bastion-eu).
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

        // After unlocking prod, broadcast reaches all 3 seeded targets.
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

        let graph = build_topology_from_connections(&[], &[]);
        assert_eq!(graph.nodes().len(), 1);
        assert_eq!(graph.nodes()[0].kind, NodeKind::LocalWorkstation);
        assert!(graph.edges().is_empty());
    }

    #[test]
    fn topology_from_real_connections_links_bastions_and_hosts() {
        let direct = Connection::new("edge".into(), "edge.example".into(), "ops".into(), 22);
        let mut behind = Connection::new("db".into(), "10.0.0.5".into(), "pg".into(), 5432);
        behind.bastion = Some("jump.example".into());

        let graph = build_topology_from_connections(&[direct.clone(), behind.clone()], &[]);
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
}
