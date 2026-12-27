use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::Database;
use bayesian_ssh::models::{Connection, Snippet, SnippetRisk, Source, SourceKind, TunnelKind};
use bayesian_ssh::services::ai::synthesis::strip_ansi_escapes;
use bayesian_ssh::services::inventory::{provider_for, sync};
use chrono::Utc;
use uuid::Uuid;

use super::topology::{
    build_topology_from_connections, connection_to_fleet_item, format_bastion_spec,
    format_tunnel_spec,
};
use super::{AppCore, FleetItem, ReplayEntry, SnippetEntry, TunnelEntry, compute_pqc_summary};
use crate::bayesian::ExtendedBayesianEngine;
use crate::events::{CoreEvent, PqcBadge, ToastLevel};
use crate::tunnels_live::{create_saved_tunnel, delete_saved_tunnel};

const MAX_CAST_PREVIEW_BYTES: u64 = 128 * 1024;
const MAX_CAST_PREVIEW_LINES: usize = 12;

impl AppCore {
    pub fn reload_from_db(&mut self) {
        let Ok(config) = AppConfig::load(Some(self.active_workspace.clone())) else {
            self.clear_db_collections();
            return;
        };
        let Ok(db) = Database::new(&config) else {
            self.clear_db_collections();
            return;
        };

        let default_bastion = format_bastion_spec(
            config.default_bastion.as_deref(),
            config.default_bastion_user.as_deref(),
        );
        let prev_pqc: HashMap<Uuid, PqcBadge> = self
            .fleet
            .iter()
            .filter(|h| !matches!(h.pqc, PqcBadge::Unknown))
            .map(|h| (h.id, h.pqc.clone()))
            .collect();

        let connections = db.list_connections(None, false).unwrap_or_default();
        let mut conn_name_by_id = HashMap::with_capacity(connections.len());
        let mut conn_uri_by_name = HashMap::with_capacity(connections.len());
        let mut fleet = Vec::with_capacity(connections.len());

        for conn in &connections {
            let mut item = connection_to_fleet_item(conn, default_bastion.as_deref());
            if let Some(badge) = prev_pqc.get(&conn.id) {
                item.pqc = badge.clone();
            }
            conn_name_by_id.insert(conn.id, conn.name.clone());
            conn_uri_by_name.insert(conn.name.clone(), item.host_uri.clone());
            fleet.push(item);
        }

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
                active: self.live_tunnels.is_active(t.id),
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

        let t_cast = std::time::Instant::now();
        let history = db
            .session_history(None, 50, None, false)
            .unwrap_or_default();
        let history_query_ms = t_cast.elapsed().as_secs_f64() * 1000.0;
        let t_previews = std::time::Instant::now();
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
                    cast_path: Some(PathBuf::from(recording_path)),
                });
            }
        }
        tracing::debug!(
            target: "bssh_perf",
            history_query_ms = format_args!("{history_query_ms:.2}"),
            cast_previews_ms = format_args!("{:.2}", t_previews.elapsed().as_secs_f64() * 1000.0),
            replays = replays.len(),
            connections = connections.len(),
            "AppCore::reload_from_db history+replays"
        );

        self.topology =
            build_topology_from_connections(&connections, &db_tunnels, default_bastion.as_deref());
        self.fleet = fleet;
        self.pqc_summary = compute_pqc_summary(&self.fleet);
        self.tunnels = tunnels;
        self.snippets = snippets;
        self.replays = replays;
        self.bayesian = bayesian;
    }

    fn clear_db_collections(&mut self) {
        self.fleet.clear();
        self.tunnels.clear();
        self.snippets.clear();
        self.replays.clear();
        self.bayesian = ExtendedBayesianEngine::new();
        self.topology = build_topology_from_connections(&[], &[], None);
        self.pqc_summary = compute_pqc_summary(&self.fleet);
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
        let user = normalize_user(&user);
        let effective_port = if port == 0 { 22 } else { port };

        let mut conn = Connection::new(name, host, user, effective_port);
        conn.bastion = bastion
            .map(|b| b.trim().to_string())
            .filter(|b| !b.is_empty());
        conn.tags = tags
            .into_iter()
            .filter_map(|t| Connection::normalize_tag(&t))
            .collect();

        let db = self.open_active_db()?;
        db.add_connection(&conn)?;
        self.reload_from_db();
        self.refresh_workspaces();

        Ok(self
            .fleet
            .iter()
            .find(|item| item.id == conn.id)
            .cloned()
            .unwrap_or_else(|| connection_to_fleet_item(&conn, None)))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "matches SSH connection edit form fields"
    )]
    pub fn update_connection(
        &mut self,
        id: Uuid,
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
        let db = self.open_active_db()?;
        let mut conn = db
            .connection(&id.to_string())?
            .ok_or_else(|| anyhow!("connection {id} not found"))?;
        conn.name = name;
        conn.host = host;
        conn.user = normalize_user(&user);
        conn.port = if port == 0 { 22 } else { port };
        conn.bastion = bastion
            .map(|b| b.trim().to_string())
            .filter(|b| !b.is_empty());
        conn.tags = tags
            .into_iter()
            .filter_map(|t| Connection::normalize_tag(&t))
            .collect();

        db.update_connection(&conn)?;
        self.reload_from_db();
        self.refresh_workspaces();

        Ok(self
            .fleet
            .iter()
            .find(|item| item.id == conn.id)
            .cloned()
            .unwrap_or_else(|| connection_to_fleet_item(&conn, None)))
    }

    pub fn delete_connection(&mut self, id: Uuid) -> Result<bool> {
        let db = self.open_active_db()?;
        let removed = db.remove_connection(&id.to_string())?;
        self.reload_from_db();
        self.refresh_workspaces();
        Ok(removed)
    }

    pub fn create_snippet(
        &mut self,
        name: String,
        command: String,
        tags: Vec<String>,
        risk: SnippetRisk,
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

        let snippet = Snippet::new(name, command, None, Vec::new(), cleaned_tags, risk);
        let db = self.open_active_db()?;
        db.add_snippet(&snippet)?;
        self.reload_from_db();
        Ok(())
    }

    pub fn delete_snippet(&mut self, id: Uuid) -> Result<()> {
        let db = self.open_active_db()?;
        let _ = db.remove_snippet(&id.to_string())?;
        self.reload_from_db();
        Ok(())
    }

    pub fn list_sources(&self) -> Vec<Source> {
        let Ok(db) = self.open_active_db() else {
            return Vec::new();
        };
        db.list_sources()
            .unwrap_or_default()
            .into_iter()
            .map(|summary| summary.source)
            .collect()
    }

    pub fn add_source(
        &mut self,
        name: String,
        kind: SourceKind,
        config: serde_json::Value,
    ) -> Result<Source> {
        let name = name.trim().to_string();
        if name.is_empty() {
            bail!("inventory source name cannot be empty");
        }
        let source = Source::new(name, kind, config);
        let db = self.open_active_db()?;
        db.add_source(&source)?;
        Ok(source)
    }

    pub fn remove_source(&mut self, id: Uuid) -> Result<()> {
        let db = self.open_active_db()?;
        db.remove_source(id, false)?;
        self.reload_from_db();
        self.refresh_workspaces();
        Ok(())
    }

    pub fn sync_source(&mut self, id: Uuid) -> Result<String> {
        let config = AppConfig::load(Some(self.active_workspace.clone()))
            .context("failed to load bssh config")?;
        let db = Database::new(&config).context("failed to open bssh SQLite database")?;
        let source = db
            .source(&id.to_string())?
            .ok_or_else(|| anyhow!("inventory source {id} not found"))?;

        let discovered = match provider_for(source.kind).fetch(&source) {
            Ok(hosts) => hosts,
            Err(err) => {
                let message = format!("{err:#}");
                let _ = db.record_sync_result(source.id, Utc::now(), Some(&message));
                return Err(err);
            }
        };

        let existing = db.connections_for_source(source.id)?;
        let taken_names = db.connection_names_not_in_source(source.id)?;
        let plan = sync::plan(&discovered, &existing, &taken_names, &source);
        let report = sync::apply(&db, &config, &source, plan, None)?;
        let _ = db.record_sync_result(source.id, Utc::now(), None);

        self.reload_from_db();
        self.refresh_workspaces();
        Ok(format!(
            "+{} added, ~{} updated, {} stale",
            report.added, report.updated, report.stale
        ))
    }

    pub fn create_tunnel(
        &mut self,
        name: String,
        connection_id: Uuid,
        kind: TunnelKind,
        bind_port: u16,
        remote_host: Option<String>,
        remote_port: Option<u16>,
    ) -> Result<()> {
        let db = self.open_active_db()?;
        let _ = create_saved_tunnel(
            &db,
            name,
            kind,
            "127.0.0.1".to_string(),
            bind_port,
            remote_host,
            remote_port,
            connection_id,
        )?;
        self.reload_from_db();
        Ok(())
    }

    pub fn delete_tunnel(&mut self, id: Uuid) -> Result<()> {
        let _ = self.live_tunnels.stop_tunnel(id);
        let db = self.open_active_db()?;
        delete_saved_tunnel(&db, id)?;
        self.reload_from_db();
        Ok(())
    }

    pub fn toggle_tunnel(&mut self, id: Uuid) {
        let is_currently_active =
            self.live_tunnels.is_active(id) || self.tunnels.iter().any(|t| t.id == id && t.active);

        if is_currently_active {
            let _ = self.live_tunnels.stop_tunnel(id);
            if let Some(tunnel) = self.tunnels.iter_mut().find(|t| t.id == id) {
                tunnel.active = false;
            }
            return;
        }

        let start_res = (|| -> Result<()> {
            let db = self.open_active_db()?;
            let tunnel = db
                .tunnel(&id.to_string())?
                .ok_or_else(|| anyhow!("saved tunnel {id} not found"))?;
            let conn = db
                .connection(&tunnel.connection_id.to_string())?
                .ok_or_else(|| anyhow!("tunnel host connection not found"))?;
            self.live_tunnels.start_tunnel(tunnel, conn)
        })();

        match start_res {
            Ok(()) => {
                if let Some(tunnel) = self.tunnels.iter_mut().find(|t| t.id == id) {
                    tunnel.active = true;
                }
            }
            Err(err) => {
                self.bus.emit(CoreEvent::Toast {
                    level: ToastLevel::Error,
                    message: format!("Tunnel start failed: {err}"),
                });
            }
        }
    }
}

fn normalize_user(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_else(|_| "root".to_string())
    } else {
        trimmed.to_string()
    }
}

pub(super) fn read_cast_preview_lines(path: &Path, max_lines: usize) -> Vec<String> {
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
