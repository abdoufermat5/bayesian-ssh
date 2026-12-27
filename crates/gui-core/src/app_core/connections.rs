use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::Database;
use bayesian_ssh::models::{Connection, Snippet, SnippetRisk, Source, SourceKind, TunnelKind};
use bayesian_ssh::services::ai::synthesis::strip_ansi_escapes;
use bayesian_ssh::services::inventory::discover::{self, DetectedSource, SourceTestResult};
use bayesian_ssh::services::inventory::secrets::{SourceSecretStore, is_secret_sentinel};
use bayesian_ssh::services::inventory::{provider_for, sync};
use chrono::Utc;
use uuid::Uuid;

use super::batch_recordings::scan_disk_recordings;
use super::topology::{
    build_topology_from_connections_with_sources, connection_to_fleet_item_with_sources,
    format_bastion_spec, format_tunnel_spec,
};
use super::{
    AppCore, ConnectionInput, FleetItem, ReplayEntry, SessionHistoryItem, SnippetEntry,
    SourceAsyncUpdate, SourceSummaryItem, TunnelEntry, compute_pqc_summary,
};
use crate::bayesian::ExtendedBayesianEngine;
use crate::credentials_live::{self, VaultStatusSnapshot};
use crate::events::{CoreEvent, PqcBadge, ToastLevel};
use crate::tunnels_live::{create_saved_tunnel, delete_saved_tunnel};

const MAX_CAST_PREVIEW_BYTES: u64 = 128 * 1024;
const MAX_CAST_PREVIEW_LINES: usize = 12;
const MAX_PARALLEL_SOURCE_SYNCS: usize = 4;
const AUTO_REFRESH_CHECK_INTERVAL: Duration = Duration::from_secs(5);

fn refresh_interval_from_source(source: &Source) -> u64 {
    source
        .config
        .get("refresh_interval_secs")
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
        })
        .unwrap_or(0)
}

fn clean_opt(raw: Option<String>) -> Option<String> {
    raw.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn sync_source_in_worker(workspace: &str, id: Uuid) -> (String, Result<String, String>) {
    let config = match AppConfig::load(Some(workspace.to_string())) {
        Ok(cfg) => cfg,
        Err(err) => {
            return (
                id.to_string(),
                Err(format!("failed to load config: {err:#}")),
            );
        }
    };
    let db = match Database::new(&config) {
        Ok(db) => db,
        Err(err) => return (id.to_string(), Err(format!("failed to open DB: {err:#}"))),
    };
    let mut source = match db.source(&id.to_string()) {
        Ok(Some(src)) => src,
        Ok(None) => {
            return (
                id.to_string(),
                Err(format!("inventory source {id} not found")),
            );
        }
        Err(err) => return (id.to_string(), Err(format!("{err:#}"))),
    };
    let source_name = source.name.clone();

    // Transparently migrate any legacy plaintext secrets into SourceSecretStore.
    if let Ok(Some(sanitized)) =
        SourceSecretStore::new().migrate_plaintext_secrets(source.id, &source.config)
        && db
            .update_source(source.id, &source.name, &sanitized)
            .is_ok()
    {
        source.config = sanitized;
    }

    let discovered = match provider_for(source.kind).fetch(&source) {
        Ok(hosts) => hosts,
        Err(err) => {
            let message = format!("{err:#}");
            let _ = db.record_sync_result(source.id, Utc::now(), Some(&message));
            return (source_name, Err(message));
        }
    };

    let result = (|| -> Result<String> {
        let existing = db.connections_for_source(source.id)?;
        let taken_names = db.connection_names_not_in_source(source.id)?;
        let plan = sync::plan(&discovered, &existing, &taken_names, &source);
        let report = sync::apply(&db, &config, &source, plan, None)?;
        let _ = db.record_sync_result(source.id, Utc::now(), None);
        Ok(format!(
            "+{} added, ~{} updated, {} stale",
            report.added, report.updated, report.stale
        ))
    })();

    match result {
        Ok(summary) => (source_name, Ok(summary)),
        Err(err) => {
            let message = format!("{err:#}");
            let _ = db.record_sync_result(source.id, Utc::now(), Some(&message));
            (source_name, Err(message))
        }
    }
}

impl AppCore {
    pub fn reload_from_db(&mut self) {
        self.transports.set_workspace(self.active_workspace.clone());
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

        let source_rows = db.list_sources().unwrap_or_default();
        let source_counts = db.list_source_host_counts().unwrap_or_default();
        let mut sources_by_id: HashMap<Uuid, Source> = HashMap::with_capacity(source_rows.len());
        let mut source_summaries = Vec::with_capacity(source_rows.len());
        for row in source_rows {
            let sid = row.source.id;
            let (host_count, stale_count) = source_counts.get(&sid).copied().unwrap_or((0, 0));
            let refresh_interval_secs = refresh_interval_from_source(&row.source);
            sources_by_id.insert(sid, row.source.clone());
            source_summaries.push(SourceSummaryItem {
                source: row.source,
                host_count,
                stale_count,
                syncing: self.source_syncing.contains(&sid),
                refresh_interval_secs,
            });
        }

        let connections = db.list_connections(None, false).unwrap_or_default();
        let mut conn_name_by_id = HashMap::with_capacity(connections.len());
        let mut conn_uri_by_name = HashMap::with_capacity(connections.len());
        let mut fleet = Vec::with_capacity(connections.len());

        for conn in &connections {
            let mut item = connection_to_fleet_item_with_sources(
                conn,
                default_bastion.as_deref(),
                &sources_by_id,
            );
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
        let mut session_history = Vec::with_capacity(history.len());
        let mut seen_cast_paths = HashSet::new();
        for entry in history {
            let uri = conn_uri_by_name
                .get(&entry.connection_name)
                .map(String::as_str)
                .unwrap_or("");
            bayesian.observe_session(&entry.connection_name, uri, None, None, None);

            let entry_id = Uuid::parse_str(&entry.session_id).unwrap_or_else(|_| Uuid::new_v4());
            let started_at = entry.started_at.format("%Y-%m-%d %H:%M UTC").to_string();
            let duration_secs = entry
                .duration
                .map(|d| d.num_seconds().max(0) as u64)
                .unwrap_or(0);
            let rec_path_buf = entry.recording_path.as_ref().map(PathBuf::from);
            session_history.push(SessionHistoryItem {
                id: entry_id,
                host: entry.connection_name.clone(),
                started_at: started_at.clone(),
                duration_secs,
                exit_code: entry.exit_code,
                recording_path: rec_path_buf.clone(),
            });

            if let Some(recording_path) = entry.recording_path {
                let rec_path = Path::new(&recording_path);
                seen_cast_paths.insert(rec_path.to_path_buf());
                let preview_lines = read_cast_preview_lines(rec_path, MAX_CAST_PREVIEW_LINES);
                let pqc_signed = Path::new(&format!("{recording_path}.sig")).exists();
                replays.push(ReplayEntry {
                    id: entry_id,
                    host: entry.connection_name,
                    recorded_at: started_at,
                    duration_secs,
                    pqc_signed,
                    preview_lines,
                    cast_path: rec_path_buf,
                });
            }
        }
        replays.extend(scan_disk_recordings(
            &config,
            &seen_cast_paths,
            MAX_CAST_PREVIEW_LINES,
        ));
        tracing::debug!(
            target: "bssh_perf",
            history_query_ms = format_args!("{history_query_ms:.2}"),
            cast_previews_ms = format_args!("{:.2}", t_previews.elapsed().as_secs_f64() * 1000.0),
            replays = replays.len(),
            connections = connections.len(),
            "AppCore::reload_from_db history+replays"
        );

        let conn_ids: Vec<Uuid> = connections.iter().map(|c| c.id).collect();
        self.vault_status = credentials_live::vault_status(&config, &conn_ids);
        self.topology = build_topology_from_connections_with_sources(
            &connections,
            &db_tunnels,
            default_bastion.as_deref(),
            &sources_by_id,
        );
        self.fleet = fleet;
        self.source_summaries = source_summaries;
        self.pqc_summary = compute_pqc_summary(&self.fleet);
        self.tunnels = tunnels;
        self.snippets = snippets;
        self.replays = replays;
        self.session_history = session_history;
        self.bayesian = bayesian;
    }

    fn clear_db_collections(&mut self) {
        self.fleet.clear();
        self.source_summaries.clear();
        self.tunnels.clear();
        self.snippets.clear();
        self.replays.clear();
        self.session_history.clear();
        self.vault_status = VaultStatusSnapshot::default();
        self.bayesian = ExtendedBayesianEngine::new();
        self.topology =
            build_topology_from_connections_with_sources(&[], &[], None, &HashMap::new());
        self.pqc_summary = compute_pqc_summary(&self.fleet);
    }

    /// Non-blocking drain of background source sync/test results and lightweight
    /// scheduled refresh checks. Returns `true` if any visible state changed.
    pub fn poll_source_updates(&mut self) -> bool {
        let mut updates = Vec::new();
        if let Ok(rx) = self.source_rx.lock() {
            while let Ok(msg) = rx.try_recv() {
                updates.push(msg);
            }
        }

        let mut changed = false;
        let mut needs_reload = false;
        for update in updates {
            match update {
                SourceAsyncUpdate::SyncFinished {
                    source_id,
                    source_name: _,
                    result: _,
                } => {
                    // Worker threads emit the completion CoreEvent::Toast right after
                    // sending SyncFinished so the event loop wakes once without duplicating toasts.
                    self.source_syncing.remove(&source_id);
                    needs_reload = true;
                    changed = true;
                }
                SourceAsyncUpdate::TestFinished { result } => {
                    self.last_source_test = Some(result);
                    changed = true;
                }
            }
        }

        if needs_reload {
            self.reload_from_db();
            self.refresh_workspaces();
        }

        if self.last_auto_refresh_check.elapsed() >= AUTO_REFRESH_CHECK_INTERVAL {
            self.last_auto_refresh_check = Instant::now();
            let now = Utc::now();
            let due_ids: Vec<Uuid> = self
                .source_summaries
                .iter()
                .filter(|item| {
                    item.source.kind != SourceKind::Team
                        && item.refresh_interval_secs > 0
                        && !self.source_syncing.contains(&item.source.id)
                })
                .filter(|item| match item.source.last_sync_at {
                    None => true,
                    Some(last) => (now - last).num_seconds() >= item.refresh_interval_secs as i64,
                })
                .map(|item| item.source.id)
                .collect();
            for id in due_ids {
                self.sync_source_async(id);
                changed = true;
            }
        }

        changed
    }

    /// Runs a single non-blocking tick across background source updates.
    pub fn tick(&mut self) -> bool {
        self.poll_source_updates()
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
        self.create_connection_full(ConnectionInput {
            name,
            host,
            user,
            port,
            bastion,
            tags,
            ..ConnectionInput::default()
        })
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
        let existing = self.get_connection(id);
        self.update_connection_with_overrides(
            id,
            ConnectionInput {
                name,
                host,
                user,
                port,
                key_path: existing.as_ref().and_then(|c| c.key_path.clone()),
                bastion,
                bastion_user: existing.as_ref().and_then(|c| c.bastion_user.clone()),
                tags,
                forward_agent: existing.as_ref().is_some_and(|c| c.forward_agent),
                use_kerberos: existing.as_ref().is_some_and(|c| c.use_kerberos),
                jump_via_hypervisor: None,
            },
        )
    }

    /// Update a connection while tracking local overrides for inventory-discovered hosts.
    pub fn update_connection_with_overrides(
        &mut self,
        id: Uuid,
        input: ConnectionInput,
    ) -> Result<FleetItem> {
        let name = input.name.trim().to_string();
        let host = input.host.trim().to_string();
        if name.is_empty() {
            bail!("connection name cannot be empty");
        }
        if host.is_empty() {
            bail!("connection host cannot be empty");
        }
        let user = normalize_user(&input.user);
        let port = if input.port == 0 { 22 } else { input.port };
        let key_path = clean_opt(input.key_path);
        let mut bastion = clean_opt(input.bastion);
        let bastion_user = clean_opt(input.bastion_user);
        let tags: Vec<String> = input
            .tags
            .into_iter()
            .filter_map(|t| Connection::normalize_tag(&t))
            .collect();

        let db = self.open_active_db()?;
        let mut conn = db
            .connection(&id.to_string())?
            .ok_or_else(|| anyhow!("connection {id} not found"))?;
        let is_discovered = conn.source_id.is_some();

        if let Some(jump) = input.jump_via_hypervisor {
            let meta = conn.provider_meta.get_or_insert_with(Default::default);
            let jump_changed = meta.jump_via_hypervisor != jump;
            let node_host = meta
                .node_host
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            meta.jump_via_hypervisor = jump;
            if is_discovered && jump_changed {
                conn.mark_override("jump_via_hypervisor");
            }
            if jump && let Some(nh) = node_host {
                let bastion_explicitly_changed = bastion != conn.bastion && bastion.is_some();
                if !bastion_explicitly_changed {
                    bastion = Some(nh);
                }
            }
        }

        if is_discovered {
            if conn.host != host {
                conn.mark_override("host");
            }
            if conn.port != port {
                conn.mark_override("port");
            }
            if conn.user != user {
                conn.mark_override("user");
            }
            if conn.bastion != bastion {
                conn.mark_override("bastion");
            }
            if conn.bastion_user != bastion_user {
                conn.mark_override("bastion_user");
            }
            if conn.key_path != key_path {
                conn.mark_override("key_path");
            }
            if conn.forward_agent != input.forward_agent {
                conn.mark_override("forward_agent");
            }
            if conn.use_kerberos != input.use_kerberos {
                conn.mark_override("use_kerberos");
            }
        }

        conn.name = name;
        conn.host = host;
        conn.user = user;
        conn.port = port;
        conn.key_path = key_path;
        conn.bastion = bastion;
        conn.bastion_user = bastion_user;
        conn.tags = tags;
        conn.forward_agent = input.forward_agent;
        conn.use_kerberos = input.use_kerberos;

        db.update_connection(&conn)?;
        self.reload_from_db();
        self.refresh_workspaces();
        Ok(self
            .fleet
            .iter()
            .find(|item| item.id == conn.id)
            .cloned()
            .unwrap_or_else(|| connection_to_fleet_item_with_sources(&conn, None, &HashMap::new())))
    }

    /// Clear all local overrides on a connection and re-sync its owning source if present.
    pub fn reset_connection_overrides(&mut self, id: Uuid) -> Result<()> {
        let db = self.open_active_db()?;
        let source_id = db.connection(&id.to_string())?.and_then(|c| c.source_id);
        db.reset_connection_overrides(id)?;
        self.reload_from_db();
        if let Some(sid) = source_id {
            self.sync_source_async(sid);
        }
        Ok(())
    }

    /// Apply bastion settings across multiple connections in one transaction.
    pub fn bulk_set_bastion(
        &mut self,
        ids: &[Uuid],
        bastion: Option<&str>,
        bastion_user: Option<&str>,
    ) -> Result<usize> {
        let db = self.open_active_db()?;
        let count = db.bulk_set_bastion(ids, bastion, bastion_user)?;
        self.reload_from_db();
        Ok(count)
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

    /// Return rich summaries for all configured sources using a single bulk host count query.
    pub fn list_source_summaries(&self) -> Vec<SourceSummaryItem> {
        let Ok(db) = self.open_active_db() else {
            return Vec::new();
        };
        let counts = db.list_source_host_counts().unwrap_or_default();
        db.list_sources()
            .unwrap_or_default()
            .into_iter()
            .map(|summary| {
                let sid = summary.source.id;
                let (host_count, stale_count) = counts.get(&sid).copied().unwrap_or((0, 0));
                let refresh_interval_secs = refresh_interval_from_source(&summary.source);
                SourceSummaryItem {
                    source: summary.source,
                    host_count,
                    stale_count,
                    syncing: self.source_syncing.contains(&sid),
                    refresh_interval_secs,
                }
            })
            .collect()
    }

    /// Inspect local files, sockets, and PATH hints without network calls or subprocesses.
    pub fn discover_local_sources(&mut self) -> Vec<DetectedSource> {
        let existing = self.list_sources();
        let detected = discover::discover_local_sources(&existing);
        self.detected_sources = detected.clone();
        detected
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
        self.reload_from_db();
        Ok(source)
    }

    /// Add an inventory source, storing secret fields in [`SourceSecretStore`] and redacting SQLite JSON.
    pub fn add_source_with_secrets(
        &mut self,
        name: String,
        kind: SourceKind,
        mut config: serde_json::Value,
        auto_sync: bool,
    ) -> Result<Source> {
        let name = name.trim().to_string();
        if name.is_empty() {
            bail!("inventory source name cannot be empty");
        }
        let mut source = Source::new(name, kind, serde_json::json!({}));
        let secret_fields = discover::secret_fields_for(kind);
        SourceSecretStore::new().store_and_redact_config(source.id, &mut config, &secret_fields)?;
        source.config = config;

        let db = self.open_active_db()?;
        db.add_source(&source)?;
        self.reload_from_db();
        if auto_sync {
            self.sync_source_async(source.id);
        }
        Ok(source)
    }

    /// Update an inventory source, preserving existing secret sentinels when new inputs are blank.
    pub fn update_source_with_secrets(
        &mut self,
        id: Uuid,
        name: String,
        mut config: serde_json::Value,
        auto_sync: bool,
    ) -> Result<Source> {
        let name = name.trim().to_string();
        if name.is_empty() {
            bail!("inventory source name cannot be empty");
        }
        let db = self.open_active_db()?;
        let mut existing = db
            .source(&id.to_string())?
            .ok_or_else(|| anyhow!("inventory source {id} not found"))?;
        let secret_fields = discover::secret_fields_for(existing.kind);

        if let Some(new_obj) = config.as_object_mut() {
            for &field in &secret_fields {
                let incoming_blank = new_obj
                    .get(field)
                    .and_then(serde_json::Value::as_str)
                    .is_none_or(|s| s.trim().is_empty());
                if incoming_blank
                    && let Some(prev) = existing
                        .config
                        .get(field)
                        .and_then(serde_json::Value::as_str)
                        .filter(|s| !s.is_empty())
                {
                    new_obj.insert(
                        field.to_string(),
                        serde_json::Value::String(prev.to_string()),
                    );
                }
            }
        }

        SourceSecretStore::new().store_and_redact_config(id, &mut config, &secret_fields)?;
        db.update_source(id, &name, &config)?;
        existing.name = name;
        existing.config = config;

        self.reload_from_db();
        if auto_sync {
            self.sync_source_async(id);
        }
        Ok(existing)
    }

    pub fn remove_source(&mut self, id: Uuid) -> Result<()> {
        self.remove_source_with_options(id, false)
    }

    /// Remove an inventory source and purge its stored secrets, optionally deleting its discovered hosts.
    pub fn remove_source_with_options(&mut self, id: Uuid, delete_hosts: bool) -> Result<()> {
        let _ = SourceSecretStore::new().delete_source(id);
        let db = self.open_active_db()?;
        db.remove_source(id, delete_hosts)?;
        self.source_syncing.remove(&id);
        self.reload_from_db();
        self.refresh_workspaces();
        Ok(())
    }

    /// Sync a single source on a background thread without blocking the UI thread.
    pub fn sync_source_async(&mut self, id: Uuid) {
        if !self.source_syncing.insert(id) {
            return;
        }
        for item in &mut self.source_summaries {
            if item.source.id == id {
                item.syncing = true;
            }
        }

        let workspace = self.active_workspace.clone();
        let tx = self.source_tx.clone();
        let bus = self.bus.clone();
        let _ = std::thread::Builder::new()
            .name(format!("bssh-source-sync-{id}"))
            .spawn(move || {
                let (source_name, result) = sync_source_in_worker(&workspace, id);
                let toast = match &result {
                    Ok(summary) => (
                        ToastLevel::Success,
                        format!("Synced '{source_name}': {summary}"),
                    ),
                    Err(err) => (
                        ToastLevel::Error,
                        format!("Sync failed ({source_name}): {err}"),
                    ),
                };
                let _ = tx.send(SourceAsyncUpdate::SyncFinished {
                    source_id: id,
                    source_name,
                    result,
                });
                bus.emit(CoreEvent::Toast {
                    level: toast.0,
                    message: toast.1,
                });
            });
    }

    /// Sync all non-Team sources concurrently in the background with bounded parallelism.
    pub fn sync_all_sources_async(&mut self) {
        let pending_ids: Vec<Uuid> = self
            .list_sources()
            .into_iter()
            .filter(|s| s.kind != SourceKind::Team && !self.source_syncing.contains(&s.id))
            .map(|s| s.id)
            .collect();
        if pending_ids.is_empty() {
            return;
        }

        for &id in &pending_ids {
            self.source_syncing.insert(id);
        }
        for item in &mut self.source_summaries {
            if self.source_syncing.contains(&item.source.id) {
                item.syncing = true;
            }
        }

        let workspace = self.active_workspace.clone();
        let tx = self.source_tx.clone();
        let bus = self.bus.clone();
        let _ = std::thread::Builder::new()
            .name("bssh-source-sync-all".to_string())
            .spawn(move || {
                let queue = Arc::new(Mutex::new(pending_ids));
                let workers = MAX_PARALLEL_SOURCE_SYNCS;
                std::thread::scope(|scope| {
                    for idx in 0..workers {
                        let queue = Arc::clone(&queue);
                        let workspace = workspace.clone();
                        let tx = tx.clone();
                        let bus = bus.clone();
                        let _ = std::thread::Builder::new()
                            .name(format!("bssh-source-sync-worker-{idx}"))
                            .spawn_scoped(scope, move || {
                                loop {
                                    let next_id = {
                                        let mut guard =
                                            queue.lock().unwrap_or_else(|p| p.into_inner());
                                        guard.pop()
                                    };
                                    let Some(id) = next_id else {
                                        break;
                                    };
                                    let (source_name, result) =
                                        sync_source_in_worker(&workspace, id);
                                    let toast = match &result {
                                        Ok(summary) => (
                                            ToastLevel::Success,
                                            format!("Synced '{source_name}': {summary}"),
                                        ),
                                        Err(err) => (
                                            ToastLevel::Error,
                                            format!("Sync failed ({source_name}): {err}"),
                                        ),
                                    };
                                    let _ = tx.send(SourceAsyncUpdate::SyncFinished {
                                        source_id: id,
                                        source_name,
                                        result,
                                    });
                                    bus.emit(CoreEvent::Toast {
                                        level: toast.0,
                                        message: toast.1,
                                    });
                                }
                            });
                    }
                });
            });
    }

    /// Test connectivity and credentials for a source candidate off the UI thread.
    pub fn test_source_async(
        &mut self,
        kind: SourceKind,
        name: String,
        mut config: serde_json::Value,
        existing_source_id: Option<Uuid>,
    ) {
        self.last_source_test = None;
        let existing_cfg = existing_source_id.and_then(|eid| {
            self.open_active_db()
                .ok()
                .and_then(|db| db.source(&eid.to_string()).ok().flatten())
                .map(|src| src.config)
        });
        if let (Some(prev_cfg), Some(new_obj)) = (existing_cfg, config.as_object_mut()) {
            for &field in &discover::secret_fields_for(kind) {
                let incoming_blank = new_obj
                    .get(field)
                    .and_then(serde_json::Value::as_str)
                    .is_none_or(|s| s.trim().is_empty());
                if incoming_blank
                    && let Some(prev) = prev_cfg
                        .get(field)
                        .and_then(serde_json::Value::as_str)
                        .filter(|s| !s.is_empty() && is_secret_sentinel(s))
                {
                    new_obj.insert(
                        field.to_string(),
                        serde_json::Value::String(prev.to_string()),
                    );
                }
            }
        }

        let mut temp_source = Source::new(name, kind, config);
        if let Some(eid) = existing_source_id {
            temp_source.id = eid;
        }
        let tx = self.source_tx.clone();
        let bus = self.bus.clone();
        let _ = std::thread::Builder::new()
            .name("bssh-source-test".to_string())
            .spawn(move || {
                let result = match provider_for(kind).test_connection(&temp_source) {
                    Ok(res) => res,
                    Err(err) => SourceTestResult {
                        ok: false,
                        summary: format!("{err:#}"),
                        ..SourceTestResult::default()
                    },
                };
                let toast = (
                    if result.ok {
                        ToastLevel::Success
                    } else {
                        ToastLevel::Error
                    },
                    format!("Source test: {}", result.summary),
                );
                let _ = tx.send(SourceAsyncUpdate::TestFinished { result });
                bus.emit(CoreEvent::Toast {
                    level: toast.0,
                    message: toast.1,
                });
            });
    }

    pub fn sync_source(&mut self, id: Uuid) -> Result<String> {
        let config = AppConfig::load(Some(self.active_workspace.clone()))
            .context("failed to load bssh config")?;
        let db = Database::new(&config).context("failed to open bssh SQLite database")?;
        let mut source = db
            .source(&id.to_string())?
            .ok_or_else(|| anyhow!("inventory source {id} not found"))?;

        if let Ok(Some(sanitized)) =
            SourceSecretStore::new().migrate_plaintext_secrets(source.id, &source.config)
            && db
                .update_source(source.id, &source.name, &sanitized)
                .is_ok()
        {
            source.config = sanitized;
        }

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

pub(super) fn normalize_user(raw: &str) -> String {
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
