//! Real Teams E2E vault bridge: device key unlock/lock, network sync via
//! `bayesian_ssh::services::teams::session::Session`, and pending device approval.
//!
//! Because [`bayesian_ssh::services::teams::session::Session`] borrows a
//! `rusqlite`-backed [`TeamsStore`] (`!Sync`, making session futures `!Send`),
//! async Teams workflows run on a short-lived dedicated OS thread driving a
//! single-threaded Tokio runtime. This never blocks UI threads or Tokio worker
//! threads and avoids nested-runtime panics.

use std::sync::Arc;

use bayesian_ssh::config::AppConfig;
use bayesian_ssh::services::teams::TeamsStore;
use bayesian_ssh::services::teams::crypto::DeviceKeys;
use bayesian_ssh::services::teams::session::{self, PendingDevice, Session};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::probes::{count_shared_connections, inspect_teams_local};
use super::{TeamsPendingDevice, TeamsVaultSnapshot, TrustWorkbenchState, trust_runtime};
use crate::events::ToastLevel;

const LOCKED_SYNC_MSG: &str = "Teams vault is locked — enter your device passphrase to sync";
const UNCONFIGURED_SYNC_MSG: &str =
    "No Teams vault configured — run `bssh teams init` or join a team";

fn map_pending_device(p: PendingDevice) -> TeamsPendingDevice {
    let device_name = p.device.name.trim();
    let email = p.email.trim();
    let label = match (device_name.is_empty(), email.is_empty()) {
        (false, false) => format!("{device_name} ({email})"),
        (false, true) => device_name.to_string(),
        (true, false) => email.to_string(),
        (true, true) => p.device.device_id.to_string(),
    };
    TeamsPendingDevice {
        device_id: p.device.device_id,
        label,
        fingerprint: p.fingerprint,
        requested_at: p.device.created_at.format("%Y-%m-%d %H:%M UTC").to_string(),
    }
}

/// Spawns a dedicated OS thread with a single-threaded Tokio runtime to drive `!Send`
/// `TeamsStore` / `Session` network workflows without blocking UI or multi-thread workers.
fn spawn_teams_worker<F>(name: &'static str, work: F) -> bool
where
    F: FnOnce(&tokio::runtime::Runtime) + Send + 'static,
{
    std::thread::Builder::new()
        .name(name.to_string())
        .spawn(move || {
            if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                work(&rt);
            }
        })
        .is_ok()
}

fn collect_team_targets(store: &TeamsStore) -> Vec<(Uuid, String)> {
    let local_sources = session::local_teams(store.database()).unwrap_or_default();
    if !local_sources.is_empty() {
        return local_sources
            .into_iter()
            .map(|(id, src)| (id, src.name))
            .collect();
    }
    store
        .list_teams()
        .unwrap_or_default()
        .into_iter()
        .map(|t| {
            let short = t.team_id.to_string();
            (t.team_id, format!("team-{}", &short[..8.min(short.len())]))
        })
        .collect()
}

fn run_teams_sync_blocking(
    rt: &tokio::runtime::Runtime,
    keys: Arc<DeviceKeys>,
) -> Result<(TeamsVaultSnapshot, ToastLevel), String> {
    let cfg = AppConfig::load(None).map_err(|e| format!("Failed to load bssh config: {e}"))?;
    let store = TeamsStore::open(&cfg).map_err(|e| format!("Failed to open Teams store: {e}"))?;
    let session = Session::with_keys(&store, &cfg, keys)
        .map_err(|e| format!("Failed to open Teams session: {e}"))?;
    let targets = collect_team_targets(&store);

    if targets.is_empty() {
        return Ok((
            TeamsVaultSnapshot {
                configured: true,
                server_url: Some(session.identity.server_url.clone()),
                unlocked: true,
                last_sync_status: "Teams identity unlocked — no team joined yet".to_string(),
                ..Default::default()
            },
            ToastLevel::Info,
        ));
    }

    let mut total_pulled = 0usize;
    let mut total_pushed = 0usize;
    let mut total_conflicts = 0usize;
    let mut waiting_for_key = false;
    let mut errors: Vec<String> = Vec::new();
    let mut pending_devices: Vec<TeamsPendingDevice> = Vec::new();
    let mut primary_name: Option<String> = None;
    let primary_team_id = targets.first().map(|(id, _)| *id);

    rt.block_on(async {
        for (team_id, fallback_name) in &targets {
            match session.sync_team(*team_id, Vec::new()).await {
                Ok(sync) => {
                    if primary_name.is_none() {
                        primary_name = Some(sync.name.unwrap_or_else(|| fallback_name.clone()));
                    }
                    if sync.waiting_for_key {
                        waiting_for_key = true;
                    } else {
                        total_pulled += sync.report.pulled;
                        total_pushed += sync.report.pushed;
                        total_conflicts += sync.report.conflicts_resolved;
                        errors.extend(sync.report.errors);
                        if sync.report.rotation_required {
                            errors.push("Team key rotation required by an admin".to_string());
                        }
                    }
                }
                Err(err) => {
                    if primary_name.is_none() {
                        primary_name = Some(fallback_name.clone());
                    }
                    errors.push(format!("{fallback_name}: {err}"));
                }
            }

            if let Ok(pending) = session.pending(*team_id).await {
                pending_devices.extend(pending.into_iter().map(map_pending_device));
            }
        }
    });

    let shared_count = count_shared_connections(store.database());
    let team_label = primary_name.as_deref().unwrap_or("team");
    let (status_msg, level) = if !errors.is_empty() {
        (
            format!("Teams sync completed with errors: {}", errors[0]),
            ToastLevel::Error,
        )
    } else if waiting_for_key {
        (
            "Waiting for a team admin to grant this device the team key".to_string(),
            ToastLevel::Warning,
        )
    } else if total_conflicts > 0 {
        (
            format!(
                "Synced {team_label} — pulled {total_pulled}, pushed {total_pushed}, \
                 {total_conflicts} conflict(s) resolved ({shared_count} shared)"
            ),
            ToastLevel::Success,
        )
    } else {
        (
            format!(
                "Synced {team_label} — pulled {total_pulled}, pushed {total_pushed} \
                 ({shared_count} shared)"
            ),
            ToastLevel::Success,
        )
    };

    Ok((
        TeamsVaultSnapshot {
            configured: true,
            team_id: primary_team_id,
            team_name: primary_name,
            server_url: Some(session.identity.server_url.clone()),
            unlocked: true,
            shared_count,
            pending_devices,
            last_sync_status: status_msg,
            ..Default::default()
        },
        level,
    ))
}

fn run_approve_device_blocking(
    rt: &tokio::runtime::Runtime,
    keys: Arc<DeviceKeys>,
    preferred_team_id: Option<Uuid>,
    device_id: Uuid,
) -> Result<(String, Vec<TeamsPendingDevice>), String> {
    let cfg = AppConfig::load(None).map_err(|e| format!("Failed to load bssh config: {e}"))?;
    let store = TeamsStore::open(&cfg).map_err(|e| format!("Failed to open Teams store: {e}"))?;
    let session = Session::with_keys(&store, &cfg, keys)
        .map_err(|e| format!("Failed to open Teams session: {e}"))?;

    let mut team_ids: Vec<Uuid> = preferred_team_id.into_iter().collect();
    for (tid, _) in collect_team_targets(&store) {
        if !team_ids.contains(&tid) {
            team_ids.push(tid);
        }
    }
    if team_ids.is_empty() {
        return Err("No team configured on this machine".to_string());
    }

    rt.block_on(async {
        for tid in &team_ids {
            let Ok(pending) = session.pending(*tid).await else {
                continue;
            };
            if let Some(target) = pending
                .into_iter()
                .find(|p| p.device.device_id == device_id)
            {
                let granted = session
                    .grant(*tid, &target.fingerprint)
                    .await
                    .map_err(|e| format!("Failed to approve device: {e}"))?;
                let remaining = session
                    .pending(*tid)
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .map(map_pending_device)
                    .collect();
                return Ok((map_pending_device(granted).label, remaining));
            }
        }
        Err("Pending device not found (already approved, revoked, or non-admin)".to_string())
    })
}

impl TrustWorkbenchState {
    /// Unlocks this machine's Teams device key in memory without logging `passphrase`.
    pub fn unlock_teams_vault(&self, passphrase: String) {
        let secret_pass = Zeroizing::new(passphrase);
        if secret_pass.is_empty() {
            self.emit_toast(
                ToastLevel::Warning,
                "Enter your Teams device passphrase to unlock".to_string(),
            );
            return;
        }
        let Some(rt) = trust_runtime() else {
            return;
        };
        let state = self.clone();
        rt.spawn(async move {
            let outcome = tokio::task::spawn_blocking(move || {
                let cfg =
                    AppConfig::load(None).map_err(|e| format!("Failed to load config: {e}"))?;
                let store =
                    TeamsStore::open(&cfg).map_err(|e| format!("Failed to open store: {e}"))?;
                let keys = session::unlock(&store, &secret_pass).map_err(|e| e.to_string())?;
                drop(secret_pass);
                Ok::<_, String>((keys, inspect_teams_local()))
            })
            .await;

            match outcome {
                Ok(Ok((keys, mut local))) => {
                    local.unlocked = true;
                    local.last_sync_status = "Teams vault unlocked — ready to sync".to_string();
                    {
                        let mut guard = state.inner.lock().unwrap_or_else(|p| p.into_inner());
                        guard.unlocked_teams_key = Some(keys);
                        local.audit_chain_valid = guard.snapshot.teams.audit_chain_valid;
                        local.audit_chain_entries = guard.snapshot.teams.audit_chain_entries;
                        local.audit_chain_detail = guard.snapshot.teams.audit_chain_detail.clone();
                        local.pending_devices = guard.snapshot.teams.pending_devices.clone();
                        guard.snapshot.teams = local;
                        guard.bump();
                    }
                    state.emit_toast(ToastLevel::Success, "Teams vault unlocked".to_string());
                }
                Ok(Err(err)) => {
                    state.emit_toast(
                        ToastLevel::Error,
                        format!("Failed to unlock Teams vault: {err}"),
                    );
                }
                Err(_) => {
                    state.emit_toast(ToastLevel::Error, "Teams unlock worker panicked".into())
                }
            }
        });
    }

    /// Drops and zeroizes the cached Teams device key from memory and marks the vault locked.
    pub fn lock_teams_vault(&self) {
        {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            guard.unlocked_teams_key = None;
            guard.snapshot.teams.unlocked = false;
            guard.snapshot.teams.pending_devices.clear();
            guard.snapshot.teams.last_sync_status = "Teams vault locked".to_string();
            guard.bump();
        }
        self.emit_toast(ToastLevel::Info, "Teams vault locked".to_string());
    }

    /// Executes a real network sync against the configured Teams server when unlocked.
    pub fn trigger_teams_sync(&self) {
        let cached_keys = self
            .inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .unlocked_teams_key
            .clone();

        let state = self.clone();
        let spawned = spawn_teams_worker("bssh-teams-sync", move |rt| {
            let local = inspect_teams_local();
            if !local.configured {
                state.apply_teams_status(local, UNCONFIGURED_SYNC_MSG.into(), ToastLevel::Warning);
                return;
            }
            let Some(keys) = cached_keys else {
                state.apply_teams_status(local, LOCKED_SYNC_MSG.into(), ToastLevel::Warning);
                return;
            };

            match run_teams_sync_blocking(rt, keys) {
                Ok((mut synced, level)) => {
                    let toast_msg = synced.last_sync_status.clone();
                    {
                        let mut guard = state.inner.lock().unwrap_or_else(|p| p.into_inner());
                        let still_unlocked = guard.unlocked_teams_key.is_some();
                        synced.unlocked = still_unlocked;
                        if !still_unlocked {
                            synced.pending_devices.clear();
                        }
                        synced.audit_chain_valid = guard.snapshot.teams.audit_chain_valid;
                        synced.audit_chain_entries = guard.snapshot.teams.audit_chain_entries;
                        synced.audit_chain_detail = guard.snapshot.teams.audit_chain_detail.clone();
                        guard.snapshot.teams = synced;
                        guard.bump();
                    }
                    state.emit_toast(level, toast_msg);
                }
                Err(err) => state.apply_teams_status(local, err, ToastLevel::Error),
            }
        });

        if !spawned {
            self.emit_toast(
                ToastLevel::Error,
                "Failed to spawn Teams sync worker thread".into(),
            );
        }
    }

    /// Approves a pending device (`grant`) using the unlocked device key and refreshes pending list.
    pub fn approve_pending_device(&self, device_id: Uuid) {
        let (cached_keys, preferred_team_id) = {
            let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            (
                guard.unlocked_teams_key.clone(),
                guard.snapshot.teams.team_id,
            )
        };
        let Some(keys) = cached_keys else {
            self.emit_toast(
                ToastLevel::Warning,
                "Teams vault is locked — enter your device passphrase to approve devices".into(),
            );
            return;
        };

        let state = self.clone();
        let spawned =
            spawn_teams_worker(
                "bssh-teams-approve",
                move |rt| match run_approve_device_blocking(rt, keys, preferred_team_id, device_id)
                {
                    Ok((label, remaining)) => {
                        {
                            let mut guard = state.inner.lock().unwrap_or_else(|p| p.into_inner());
                            if guard.unlocked_teams_key.is_some() {
                                guard.snapshot.teams.pending_devices = remaining;
                            }
                            guard.bump();
                        }
                        state.emit_toast(
                            ToastLevel::Success,
                            format!("Approved Teams device: {label}"),
                        );
                    }
                    Err(err) => state.emit_toast(ToastLevel::Error, err),
                },
            );

        if !spawned {
            self.emit_toast(
                ToastLevel::Error,
                "Failed to spawn Teams approval worker thread".into(),
            );
        }
    }

    fn apply_teams_status(&self, mut next: TeamsVaultSnapshot, msg: String, level: ToastLevel) {
        next.last_sync_status = msg.clone();
        {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            next.unlocked = guard.unlocked_teams_key.is_some();
            if next.unlocked {
                next.pending_devices = guard.snapshot.teams.pending_devices.clone();
            }
            next.audit_chain_valid = guard.snapshot.teams.audit_chain_valid;
            next.audit_chain_entries = guard.snapshot.teams.audit_chain_entries;
            next.audit_chain_detail = guard.snapshot.teams.audit_chain_detail.clone();
            guard.snapshot.teams = next;
            guard.bump();
        }
        self.emit_toast(level, msg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bssh_teams_proto::api::DeviceInfo;
    use bssh_teams_proto::wire::Fixed;
    use chrono::Utc;

    use crate::events::EventBus;

    #[test]
    fn lock_teams_vault_clears_unlocked_state_and_bumps_revision() {
        let state = TrustWorkbenchState::new(EventBus::new());
        let initial_rev = state.revision();
        {
            let mut guard = state.inner.lock().unwrap_or_else(|p| p.into_inner());
            guard.unlocked_teams_key = Some(Arc::new(DeviceKeys::generate()));
            guard.snapshot.teams.unlocked = true;
            guard
                .snapshot
                .teams
                .pending_devices
                .push(TeamsPendingDevice {
                    device_id: Uuid::new_v4(),
                    label: "laptop".into(),
                    fingerprint: "SHA256:abc".into(),
                    requested_at: "2026-01-01 00:00 UTC".into(),
                });
        }

        state.lock_teams_vault();

        let snap = state.snapshot();
        assert!(!snap.teams.unlocked);
        assert!(snap.teams.pending_devices.is_empty());
        assert!(state.revision() > initial_rev);
    }

    #[test]
    fn maps_pending_device_label_and_fields() {
        let id = Uuid::new_v4();
        let pending = PendingDevice {
            email: "alice@example.com".into(),
            fingerprint: "SHA256:testfp".into(),
            device: DeviceInfo {
                device_id: id,
                account_id: Uuid::new_v4(),
                name: "thinkpad".into(),
                x25519_public: Fixed([1u8; 32]),
                ed25519_public: Fixed([2u8; 32]),
                created_at: Utc::now(),
                revoked_at: None,
            },
        };
        let mapped = map_pending_device(pending);
        assert_eq!(mapped.device_id, id);
        assert_eq!(mapped.label, "thinkpad (alice@example.com)");
        assert_eq!(mapped.fingerprint, "SHA256:testfp");
        assert!(mapped.requested_at.ends_with("UTC"));
    }
}
