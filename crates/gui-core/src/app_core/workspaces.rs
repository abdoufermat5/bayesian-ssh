use std::collections::HashSet;
use std::path::PathBuf;

use anyhow::{Result, bail};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::Database;
use bayesian_ssh::models::{Connection, Source, SourceKind};
use bayesian_ssh::services::inventory::{InventoryProvider, ssh_config::SshConfigProvider};

use super::{AppCore, WorkspaceSummary, WorkspaceSwitchImpact};
use crate::events::{CoreEvent, ToastLevel};
use crate::pair_client::PairConnectionStatus;

impl AppCore {
    /// Scans `~/.config/bayesian-ssh/environments/` and refreshes workspace metadata and host counts.
    pub fn refresh_workspaces(&mut self) {
        let mut names: HashSet<String> = HashSet::new();
        names.insert("default".to_string());
        names.insert(self.active_workspace.clone());

        if let Some(envs_dir) = environments_root_dir()
            && let Ok(entries) = std::fs::read_dir(&envs_dir)
        {
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|ft| ft.is_dir())
                    && let Some(name) = entry.file_name().to_str()
                    && AppConfig::validate_env_name(name).is_ok()
                {
                    names.insert(name.to_string());
                }
            }
        }

        let mut sorted: Vec<String> = names.into_iter().collect();
        sorted.sort_by(|a, b| match (a.as_str(), b.as_str()) {
            ("default", "default") => std::cmp::Ordering::Equal,
            ("default", _) => std::cmp::Ordering::Less,
            (_, "default") => std::cmp::Ordering::Greater,
            _ => a.cmp(b),
        });

        self.workspaces = sorted
            .into_iter()
            .map(|name| {
                let is_active = name == self.active_workspace;
                let host_count = if is_active {
                    self.fleet.len()
                } else {
                    count_hosts_for_env(&name)
                };
                WorkspaceSummary {
                    name,
                    host_count,
                    is_active,
                }
            })
            .collect();
    }

    /// Inspects live operations before a workspace switch so the UI can warn when appropriate.
    pub fn inspect_workspace_switch_impact(&self) -> WorkspaceSwitchImpact {
        let active_remote_sessions = self
            .sessions
            .list_sessions()
            .into_iter()
            .filter(|s| s.workspace == self.active_workspace && !s.host_uri.starts_with("local://"))
            .count();
        let pair_client_active = matches!(
            self.pair_client.status(),
            PairConnectionStatus::Connected { .. }
        );
        WorkspaceSwitchImpact {
            active_broadcast: self.broadcast_active,
            active_pair_ops: self.pair_ops.state().active || pair_client_active,
            pending_ai_proposals: self
                .ai_proposals
                .iter()
                .filter(|p| p.approved.is_none())
                .count()
                + self.ai_control.pending_count(),
            active_remote_sessions,
            active_tunnels: self
                .tunnels
                .iter()
                .filter(|t| t.active || self.live_tunnels.is_active(t.id))
                .count(),
        }
    }

    /// Switches the active workspace environment and safely disarms transient cross-env state.
    pub fn switch_workspace(&mut self, name: &str) -> Result<()> {
        let trimmed = name.trim();
        AppConfig::validate_env_name(trimmed)?;
        AppConfig::set_active_env(trimmed)?;
        let _ = AppConfig::load(Some(trimmed.to_string()))?;
        self.finalize_workspace_transition(trimmed, false);
        Ok(())
    }

    /// Creates a new isolated workspace environment and activates it immediately.
    pub fn create_workspace(&mut self, name: &str) -> Result<()> {
        let trimmed = name.trim();
        AppConfig::validate_env_name(trimmed)?;
        let _ = AppConfig::load(Some(trimmed.to_string()))?;
        AppConfig::set_active_env(trimmed)?;
        self.finalize_workspace_transition(trimmed, true);
        Ok(())
    }

    /// Disarms cross-workspace hazards (broadcast, prod unlock, pair-ops write, AI proposals)
    /// without mutating disk config, returning `(prev_workspace, disarmed_broadcast)`.
    pub(super) fn disarm_transient_state_for_switch(
        &mut self,
        next_workspace: &str,
    ) -> (String, bool) {
        let prev_workspace = self.active_workspace.clone();
        let disarmed_broadcast = self.broadcast_active;
        self.broadcast_active = false;
        self.broadcast.lock_prod();
        if self.pair_ops.state().active {
            self.pair_ops.revoke_all_input();
        }
        if !matches!(
            self.pair_client.status(),
            PairConnectionStatus::Disconnected
        ) {
            self.pair_client.revoke_all_input();
        }
        self.ai_proposals.clear();
        self.live_tunnels.stop_all();
        for t in &mut self.tunnels {
            t.active = false;
        }
        self.active_workspace = next_workspace.to_string();
        (prev_workspace, disarmed_broadcast)
    }

    /// Disarms cross-workspace hazards and reloads the isolated database while keeping running
    /// PTY sessions alive and tagged with their origin workspace.
    fn finalize_workspace_transition(&mut self, next_workspace: &str, created: bool) {
        let (prev_workspace, disarmed_broadcast) =
            self.disarm_transient_state_for_switch(next_workspace);
        self.reload_from_db();
        self.refresh_workspaces();
        self.ai_control.refresh_for_workspace(next_workspace);
        self.scheduler.set_workspace(next_workspace);
        self.refresh_scheduler();

        let carried_sessions = self
            .sessions
            .list_sessions()
            .into_iter()
            .filter(|s| s.workspace != next_workspace)
            .count();

        let verb = if created { "Created" } else { "Switched" };
        let detail = if disarmed_broadcast && carried_sessions > 0 {
            format!(
                "{next_workspace} (Broadcast stopped · {carried_sessions} session(s) from {prev_workspace} still open)"
            )
        } else if disarmed_broadcast {
            format!("{next_workspace} (Broadcast stopped & prod re-locked)")
        } else if carried_sessions > 0 {
            format!(
                "{next_workspace} ({carried_sessions} session(s) from {prev_workspace} kept alive)"
            )
        } else {
            next_workspace.to_string()
        };

        self.bus.emit(CoreEvent::Toast {
            level: if disarmed_broadcast {
                ToastLevel::Warning
            } else {
                ToastLevel::Success
            },
            message: format!("{verb} workspace: {detail}"),
        });
    }

    /// Probes `~/.ssh/config` and returns `(path, discoverable_host_count)` without modifying storage.
    pub fn ssh_config_preview(&self) -> (PathBuf, usize) {
        let path = dirs::home_dir()
            .map(|h| h.join(".ssh/config"))
            .unwrap_or_else(|| PathBuf::from("~/.ssh/config"));
        if !path.exists() {
            return (path, 0);
        }
        let source = Source::new(
            "ssh-config".to_string(),
            SourceKind::SshConfig,
            serde_json::json!({ "path": path.to_string_lossy() }),
        );
        let count = SshConfigProvider
            .fetch(&source)
            .map(|hosts| hosts.len())
            .unwrap_or(0);
        (path, count)
    }

    /// Imports hosts discovered from `~/.ssh/config` into the active workspace database.
    ///
    /// Skips host aliases that already exist in the workspace and returns the count added.
    pub fn import_ssh_config(&mut self) -> Result<usize> {
        let path = dirs::home_dir()
            .map(|h| h.join(".ssh/config"))
            .unwrap_or_else(|| PathBuf::from("~/.ssh/config"));
        if !path.exists() {
            bail!("SSH config not found at {}", path.display());
        }
        let source = Source::new(
            "ssh-config".to_string(),
            SourceKind::SshConfig,
            serde_json::json!({ "path": path.to_string_lossy() }),
        );
        let discovered = SshConfigProvider.fetch(&source)?;
        let db = self.open_active_db()?;
        let existing_names: HashSet<String> = db
            .list_connections(None, false)
            .unwrap_or_default()
            .into_iter()
            .map(|c| c.name.to_ascii_lowercase())
            .collect();

        let fallback_user = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_else(|_| "root".to_string());
        let mut imported = 0usize;
        let mut seen = existing_names;

        for host in discovered {
            let alias = host.name.trim().to_string();
            if alias.is_empty() || !seen.insert(alias.to_ascii_lowercase()) {
                continue;
            }
            let target_host = host.host.trim().to_string();
            if target_host.is_empty() {
                continue;
            }
            let user = host
                .user
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty())
                .unwrap_or(&fallback_user)
                .to_string();
            let port = host.port.unwrap_or(22);
            let mut conn = Connection::new(alias, target_host, user, port);
            conn.bastion = host.bastion;
            conn.bastion_user = host.bastion_user;
            conn.key_path = host.key_path;
            conn.tags = host
                .tags
                .into_iter()
                .filter_map(|t| Connection::normalize_tag(&t))
                .collect();
            if db.add_connection(&conn).is_ok() {
                imported += 1;
            }
        }

        self.reload_from_db();
        self.refresh_workspaces();
        Ok(imported)
    }

    /// Returns `true` when the GPUI onboarding flow has already been completed or hosts exist.
    pub fn should_show_onboarding(&self) -> bool {
        if !self.fleet.is_empty() {
            return false;
        }
        onboarding_marker_path().is_none_or(|p| !p.exists())
    }

    /// Persists the GPUI onboarding completion marker so first-run setup does not re-open automatically.
    pub fn mark_onboarding_completed(&self) {
        if let Some(path) = onboarding_marker_path() {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(path, "completed\n");
        }
    }
}

fn environments_root_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("bayesian-ssh").join("environments"))
}

fn onboarding_marker_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("bayesian-ssh").join("gpui_onboarded"))
}

fn count_hosts_for_env(env_name: &str) -> usize {
    // Fast-path: avoid opening/initializing SQLite if this environment has no history.db yet.
    if let Some(root) = environments_root_dir()
        && !root.join(env_name).join("history.db").exists()
    {
        return 0;
    }
    let Ok(config) = AppConfig::load(Some(env_name.to_string())) else {
        return 0;
    };
    let Ok(db) = Database::new(&config) else {
        return 0;
    };
    db.list_connections(None, false)
        .map(|list| list.len())
        .unwrap_or(0)
}
