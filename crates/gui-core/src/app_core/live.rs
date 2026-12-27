use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::Database;
use uuid::Uuid;

use super::AppCore;
use crate::events::{CoreEvent, PqcBadge, ToastLevel};
use crate::settings_store;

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

        let live_statuses = self.live_tunnels.all_statuses();
        for tunnel in &mut self.tunnels {
            if let Some(live) = live_statuses.get(&tunnel.id)
                && tunnel.active != live.active
            {
                tunnel.active = live.active;
                changed = true;
            }
        }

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

        if self.poll_source_updates() {
            changed = true;
        }

        changed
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
