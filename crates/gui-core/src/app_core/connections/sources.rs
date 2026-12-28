use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow, bail};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::Database;
use bayesian_ssh::models::{Source, SourceKind};
use bayesian_ssh::services::inventory::discover::{self, DetectedSource, SourceTestResult};
use bayesian_ssh::services::inventory::secrets::{SourceSecretStore, is_secret_sentinel};
use bayesian_ssh::services::inventory::{provider_for, sync};
use chrono::Utc;
use uuid::Uuid;

use super::refresh_interval_from_source;
use crate::app_core::{AppCore, SourceAsyncUpdate, SourceSummaryItem};
use crate::events::{CoreEvent, ToastLevel};

const MAX_PARALLEL_SOURCE_SYNCS: usize = 4;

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
}
