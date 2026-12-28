use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use anyhow::{Result, anyhow, bail};
use bayesian_ssh::models::Connection;
use bayesian_ssh::services::ai::synthesis::strip_ansi_escapes;
use uuid::Uuid;

use crate::app_core::topology::connection_to_fleet_item_with_sources;
use crate::app_core::{AppCore, ConnectionInput, FleetItem};

const MAX_CAST_PREVIEW_BYTES: u64 = 128 * 1024;

fn clean_opt(raw: Option<String>) -> Option<String> {
    raw.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

impl AppCore {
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
}

pub(in crate::app_core) fn normalize_user(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_else(|_| "root".to_string())
    } else {
        trimmed.to_string()
    }
}

pub(in crate::app_core) fn read_cast_preview_lines(path: &Path, max_lines: usize) -> Vec<String> {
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
