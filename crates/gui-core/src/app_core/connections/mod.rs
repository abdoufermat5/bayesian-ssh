mod host_crud;
mod snippets_tunnels;
mod sources;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::Database;
use bayesian_ssh::models::{Source, SourceKind};
use chrono::Utc;
use uuid::Uuid;

pub(super) use self::host_crud::{normalize_user, read_cast_preview_lines};
use super::batch_recordings::scan_disk_recordings;
use super::topology::{
    build_topology_from_connections_with_sources, connection_to_fleet_item_with_sources,
    format_bastion_spec, format_tunnel_spec,
};
use super::{
    AppCore, ReplayEntry, SessionHistoryItem, SnippetEntry, SourceAsyncUpdate, SourceSummaryItem,
    TunnelEntry, compute_pqc_summary,
};
use crate::bayesian::ExtendedBayesianEngine;
use crate::credentials_live::{self, VaultStatusSnapshot};
use crate::events::PqcBadge;

const MAX_CAST_PREVIEW_LINES: usize = 12;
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
}
