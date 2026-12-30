use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::Database;
use bayesian_ssh::services::update::{clear_cache, default_cache_path};
use uuid::Uuid;

use super::AppCore;
use crate::events::{CoreEvent, PqcBadge, ToastLevel};
use crate::settings_store::{self, UpdateChannelSetting};
use crate::update_live::UpdateUiStatus;

impl AppCore {
    /// Opens an asynchronous SFTP session against a saved host in the active workspace DB.
    pub fn connect_sftp_for_host(&mut self, host_id: Uuid) -> Result<()> {
        let db = self.open_active_db()?;
        let conn = db
            .connection(&host_id.to_string())?
            .ok_or_else(|| anyhow!("connection {host_id} not found in active workspace"))?;
        self.remote_sftp.connect(conn);
        Ok(())
    }

    /// Launches a bounded-concurrency live SSH PQC KEX fleet scan across `self.fleet`.
    ///
    /// Results are stored in `self.pending_pqc_result` and drained on the UI thread via
    /// [`Self::poll_background_updates`].
    pub fn trigger_pqc_fleet_scan(&mut self) {
        let hosts: Vec<(Uuid, String, String, u16)> = self
            .fleet
            .iter()
            .map(|item| (item.id, item.name.clone(), item.host_uri.clone(), 22))
            .collect();
        let pending = Arc::clone(&self.pending_pqc_result);
        self.trust.start_pqc_fleet_scan(
            hosts,
            Arc::new(move |summary, badges| {
                let mut guard = pending.lock().unwrap_or_else(|p| p.into_inner());
                *guard = Some((summary, badges));
            }),
        );
    }

    /// Drains completed background updates (PQC scans, live tunnel state transitions,
    /// and Pair Ops peers) into synchronous UI-facing fields. Returns `true` if anything changed.
    pub fn poll_background_updates(&mut self) -> bool {
        let mut changed = false;

        let pending_pqc = self
            .pending_pqc_result
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        if let Some((summary, badges)) = pending_pqc {
            self.pqc_summary = summary;
            let badge_map: HashMap<Uuid, PqcBadge> = badges.into_iter().collect();
            for item in &mut self.fleet {
                if let Some(badge) = badge_map.get(&item.id) {
                    item.pqc = badge.clone();
                }
            }
            changed = true;
        }

        let tunnel_rev = self.live_tunnels.revision();
        if tunnel_rev != self.last_tunnel_revision {
            self.last_tunnel_revision = tunnel_rev;
            let live_statuses = self.live_tunnels.all_statuses();
            for tunnel in &mut self.tunnels {
                if let Some(live) = live_statuses.get(&tunnel.id)
                    && tunnel.active != live.active
                {
                    tunnel.active = live.active;
                    changed = true;
                }
            }
        }

        let pair_rev = self.pair_client.revision();
        if pair_rev != self.last_pair_revision {
            self.last_pair_revision = pair_rev;
            let client_peers = self.pair_client.peers();
            for peer in client_peers {
                let exists = self
                    .pair_ops
                    .state()
                    .peers
                    .iter()
                    .any(|p| p.device_id == peer.device_id);
                if !exists {
                    self.pair_ops
                        .add_peer(peer.device_id, peer.display_name, peer.verified_pqc);
                    changed = true;
                }
            }
        }

        if self.poll_source_updates() {
            changed = true;
        }

        if self.updater.poll(&mut self.update_state) {
            changed = true;
        }

        if self.scheduler.poll(&mut self.scheduler_snapshot) {
            changed = true;
        }

        changed
    }

    /// Forces a background GitHub release check using the configured update channel.
    pub fn check_for_updates_async(&mut self) {
        if self.updater.is_busy() {
            return;
        }
        self.update_state.status = UpdateUiStatus::Checking;
        self.updater
            .check_async(self.settings.update_channel, true, false);
    }

    /// Downloads, verifies, and installs the currently available release in the background.
    pub fn install_available_update_async(&mut self) {
        let UpdateUiStatus::Available(release) = self.update_state.status.clone() else {
            return;
        };
        if self.updater.is_busy() {
            return;
        }
        self.update_state.status = UpdateUiStatus::Verifying;
        self.updater
            .install_async(release, self.update_state.install_method.clone(), false);
    }

    /// Dismisses the top-level update pill for `version` and persists the preference.
    pub fn dismiss_update_badge(&mut self, version: String) {
        self.settings.dismissed_update_version = Some(version);
        let _ = self.save_settings();
    }

    /// Switches update channel, clears the local update cache, persists settings, and resets status.
    pub fn set_update_channel(&mut self, channel: UpdateChannelSetting) {
        self.settings.update_channel = channel;
        clear_cache(&default_cache_path());
        let _ = self.save_settings();
        self.update_state.status = UpdateUiStatus::Idle;
        self.update_state.last_checked_at = None;
    }

    /// Enables or disables automatic background update checks and persists settings.
    pub fn set_auto_check_updates(&mut self, enabled: bool) {
        self.settings.auto_check_updates = enabled;
        let _ = self.save_settings();
    }

    /// Returns `Some((version, is_ready_to_restart))` when the update badge should be displayed.
    pub fn should_show_update_pill(&self) -> Option<(&str, bool)> {
        match &self.update_state.status {
            UpdateUiStatus::ReadyToRestart { version, .. } => Some((version.as_str(), true)),
            UpdateUiStatus::Available(release) => {
                let dismissed = self.settings.dismissed_update_version.as_deref()
                    == Some(release.version.as_str());
                (!dismissed).then_some((release.version.as_str(), false))
            }
            _ => None,
        }
    }

    /// Synchronizes current theme & GPU effects into `self.settings` and writes `gui-settings.json` atomically.
    pub fn save_settings(&mut self) -> Result<()> {
        self.settings.theme = self.theme;
        self.settings.effects = self.effects.clone();
        settings_store::save(&self.settings)
    }

    /// Copies a local SSH public key to a saved fleet host via non-interactive `ssh-copy-id`.
    pub fn copy_ssh_key_to_host(&self, pub_key_path: String, host_id: Uuid) {
        match self
            .open_active_db()
            .and_then(|db| db.connection(&host_id.to_string()))
        {
            Ok(Some(conn)) => self.trust.copy_key_to_host(pub_key_path, conn),
            Ok(None) => self.bus.emit(CoreEvent::Toast {
                level: ToastLevel::Error,
                message: format!("Host {host_id} not found in active workspace"),
            }),
            Err(err) => self.bus.emit(CoreEvent::Toast {
                level: ToastLevel::Error,
                message: format!("Failed to load host for ssh-copy-id: {err}"),
            }),
        }
    }

    /// Runs the local security audit against the active workspace configuration and hosts.
    pub fn run_security_audit(&self) {
        match AppConfig::load(Some(self.active_workspace.clone())).and_then(|config| {
            let conns = Database::new(&config)?.list_connections(None, false)?;
            Ok((config, conns))
        }) {
            Ok((config, conns)) => self.trust.run_security_audit(config, conns),
            Err(err) => self.bus.emit(CoreEvent::Toast {
                level: ToastLevel::Error,
                message: format!("Failed to launch security audit: {err}"),
            }),
        }
    }

    /// Tightens insecure local SSH private key permissions to `0600` (Unix) and re-runs audit.
    pub fn fix_ssh_key_permissions(&self) {
        match AppConfig::load(Some(self.active_workspace.clone())).and_then(|config| {
            let conns = Database::new(&config)?.list_connections(None, false)?;
            Ok((config, conns))
        }) {
            Ok((config, conns)) => self.trust.fix_key_permissions(config, conns),
            Err(err) => self.bus.emit(CoreEvent::Toast {
                level: ToastLevel::Error,
                message: format!("Failed to fix SSH key permissions: {err}"),
            }),
        }
    }
}
