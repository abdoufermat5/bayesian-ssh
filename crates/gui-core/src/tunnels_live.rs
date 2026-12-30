//! Live SSH tunnel runtime manager & SQLite CRUD helpers for `bssh-gui-core`.
//!
//! Supervises real `-L`, `-R`, and `-D` SSH port-forwarding tunnels via
//! `bayesian_ssh::services::tunnel::TunnelSupervisor` on a dedicated background
//! Tokio runtime so UI threads never block or panic without a reactor.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Result, bail};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::Database;
use bayesian_ssh::models::{Connection, Tunnel, TunnelKind, TunnelRuntimeState};
use bayesian_ssh::services::tunnel::{SupervisedTunnel, TunnelSupervisor, validate_tunnel};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::events::{CoreEvent, EventBus, ToastLevel};
use crate::runtime::shared_runtime;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveTunnelStatus {
    pub id: Uuid,
    pub active: bool,
    pub status_label: String,
    pub active_conns: u32,
    pub bytes_transferred: u64,
    pub last_error: Option<String>,
}

impl LiveTunnelStatus {
    pub fn stopped(id: Uuid) -> Self {
        Self {
            id,
            active: false,
            status_label: "Stopped".to_string(),
            active_conns: 0,
            bytes_transferred: 0,
            last_error: None,
        }
    }
}

struct ManagerInner {
    bus: EventBus,
    running: HashMap<Uuid, SupervisedTunnel>,
    statuses: HashMap<Uuid, LiveTunnelStatus>,
    revision: Arc<AtomicU64>,
}

impl ManagerInner {
    fn bump_revision(&self) {
        self.revision.fetch_add(1, Ordering::Release);
    }
}

#[derive(Clone)]
pub struct LiveTunnelManager {
    inner: Arc<Mutex<ManagerInner>>,
    revision: Arc<AtomicU64>,
}

impl LiveTunnelManager {
    pub fn new(bus: EventBus) -> Self {
        let revision = Arc::new(AtomicU64::new(0));
        Self {
            inner: Arc::new(Mutex::new(ManagerInner {
                bus,
                running: HashMap::new(),
                statuses: HashMap::new(),
                revision: Arc::clone(&revision),
            })),
            revision,
        }
    }

    /// Lock-free monotonic revision counter bumped on every tunnel status transition.
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    /// Validate `tunnel` and launch a real supervised SSH forward in the background.
    pub fn start_tunnel(&self, tunnel: Tunnel, conn: Connection) -> Result<()> {
        validate_tunnel(&tunnel)?;

        let tunnel_id = tunnel.id;
        let tunnel_name = tunnel.name.clone();
        {
            let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(existing) = guard.running.get(&tunnel_id)
                && !existing.is_finished()
            {
                bail!("tunnel '{tunnel_name}' ({tunnel_id}) is already running");
            }
        }

        let supervisor = TunnelSupervisor::new(AppConfig::load(None).unwrap_or_default());
        let (supervised, mut rx) = {
            let _enter = shared_runtime().enter();
            let supervised = supervisor.spawn(tunnel, conn);
            let rx = supervised.subscribe();
            (supervised, rx)
        };

        let initial_status = status_from_runtime_state(tunnel_id, &supervised.state(), 0);
        let bus = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            guard.running.insert(tunnel_id, supervised);
            guard.statuses.insert(tunnel_id, initial_status);
            guard.bump_revision();
            guard.bus.clone()
        };

        bus.emit(CoreEvent::Toast {
            level: ToastLevel::Info,
            message: format!("Starting tunnel '{tunnel_name}'..."),
        });

        let inner = Arc::clone(&self.inner);
        shared_runtime().spawn(async move {
            let mut last_notified = String::new();
            while rx.changed().await.is_ok() {
                let state = rx.borrow_and_update().clone();
                let (next_status, bus) = {
                    let mut guard = inner.lock().unwrap_or_else(|p| p.into_inner());
                    let prev_bytes = guard
                        .statuses
                        .get(&tunnel_id)
                        .map_or(0, |s| s.bytes_transferred);
                    let status = status_from_runtime_state(tunnel_id, &state, prev_bytes);
                    guard.statuses.insert(tunnel_id, status.clone());
                    if matches!(
                        state,
                        TunnelRuntimeState::Stopped | TunnelRuntimeState::Failed { .. }
                    ) {
                        guard.running.remove(&tunnel_id);
                    }
                    guard.bump_revision();
                    (status, guard.bus.clone())
                };

                if next_status.status_label != last_notified {
                    last_notified.clone_from(&next_status.status_label);
                    emit_state_toast(&bus, &tunnel_name, &state);
                }
            }
        });

        Ok(())
    }

    /// Request graceful cancellation and await `SupervisedTunnel::stop().await` on the runtime.
    pub fn stop_tunnel(&self, tunnel_id: Uuid) -> Result<()> {
        let (removed, bus) = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let removed = guard.running.remove(&tunnel_id);
            guard
                .statuses
                .insert(tunnel_id, LiveTunnelStatus::stopped(tunnel_id));
            guard.bump_revision();
            (removed, guard.bus.clone())
        };

        if let Some(supervised) = removed {
            let name = supervised.name().to_string();
            supervised.request_stop();
            shared_runtime().spawn(async move {
                supervised.stop().await;
            });
            bus.emit(CoreEvent::Toast {
                level: ToastLevel::Info,
                message: format!("Stopped tunnel '{name}'"),
            });
        }
        Ok(())
    }

    pub fn is_active(&self, tunnel_id: Uuid) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .statuses
            .get(&tunnel_id)
            .is_some_and(|s| s.active)
    }

    pub fn status(&self, tunnel_id: Uuid) -> LiveTunnelStatus {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .statuses
            .get(&tunnel_id)
            .cloned()
            .unwrap_or_else(|| LiveTunnelStatus::stopped(tunnel_id))
    }

    pub fn all_statuses(&self) -> HashMap<Uuid, LiveTunnelStatus> {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .statuses
            .clone()
    }

    pub fn stop_all(&self) {
        let drained: Vec<SupervisedTunnel> = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let drained: Vec<SupervisedTunnel> = guard.running.drain().map(|(_, t)| t).collect();
            for status in guard.statuses.values_mut() {
                *status = LiveTunnelStatus::stopped(status.id);
            }
            if !drained.is_empty() || !guard.statuses.is_empty() {
                guard.bump_revision();
            }
            drained
        };

        for t in &drained {
            t.request_stop();
        }
        if !drained.is_empty() {
            shared_runtime().spawn(async move {
                for t in drained {
                    t.stop().await;
                }
            });
        }
    }
}

fn emit_state_toast(bus: &EventBus, tunnel_name: &str, state: &TunnelRuntimeState) {
    match state {
        TunnelRuntimeState::Active { .. } => bus.emit(CoreEvent::Toast {
            level: ToastLevel::Success,
            message: format!("Tunnel '{tunnel_name}' active"),
        }),
        TunnelRuntimeState::Failed { reason, .. } => bus.emit(CoreEvent::Toast {
            level: ToastLevel::Error,
            message: format!("Tunnel '{tunnel_name}' failed: {reason}"),
        }),
        TunnelRuntimeState::Reconnecting {
            attempt,
            last_error,
            ..
        } => bus.emit(CoreEvent::Toast {
            level: ToastLevel::Warning,
            message: format!("Tunnel '{tunnel_name}' reconnecting (#{attempt}): {last_error}"),
        }),
        TunnelRuntimeState::Stopped | TunnelRuntimeState::Starting => {}
    }
}

/// Convert a supervisor [`TunnelRuntimeState`] into a UI-friendly [`LiveTunnelStatus`].
pub fn status_from_runtime_state(
    id: Uuid,
    state: &TunnelRuntimeState,
    bytes_transferred: u64,
) -> LiveTunnelStatus {
    let (active, status_label, active_conns, last_error) = match state {
        TunnelRuntimeState::Stopped => (false, "Stopped".to_string(), 0, None),
        TunnelRuntimeState::Starting => (true, "Starting".to_string(), 0, None),
        TunnelRuntimeState::Active { active_conns, .. } => {
            (true, "Active".to_string(), *active_conns, None)
        }
        TunnelRuntimeState::Reconnecting {
            attempt,
            last_error,
            ..
        } => (
            true,
            format!("Reconnecting (#{attempt})"),
            0,
            Some(last_error.clone()),
        ),
        TunnelRuntimeState::Failed { reason, .. } => {
            (false, "Failed".to_string(), 0, Some(reason.clone()))
        }
    };
    LiveTunnelStatus {
        id,
        active,
        status_label,
        active_conns,
        bytes_transferred,
        last_error,
    }
}

/// Persist a new named SSH tunnel definition into SQLite after validation.
#[expect(
    clippy::too_many_arguments,
    reason = "matches gui-core tunnel CRUD contract"
)]
pub fn create_saved_tunnel(
    db: &Database,
    name: String,
    kind: TunnelKind,
    bind_host: String,
    bind_port: u16,
    remote_host: Option<String>,
    remote_port: Option<u16>,
    connection_id: Uuid,
) -> Result<Tunnel> {
    let trimmed_name = name.trim().to_string();
    if trimmed_name.is_empty() {
        bail!("tunnel name cannot be empty");
    }
    let tunnel = Tunnel::new(
        trimmed_name,
        connection_id,
        kind,
        bind_host,
        bind_port,
        remote_host,
        remote_port,
        true,
        None,
    );
    validate_tunnel(&tunnel)?;
    db.add_tunnel(&tunnel)?;
    Ok(tunnel)
}

/// Delete a saved SSH tunnel by UUID from SQLite.
pub fn delete_saved_tunnel(db: &Database, id: Uuid) -> Result<()> {
    let removed = db.remove_tunnel(&id.to_string())?;
    if !removed {
        bail!("saved tunnel {id} not found");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use tempfile::tempdir;

    #[test]
    fn maps_all_runtime_states_to_live_status() {
        let id = Uuid::new_v4();
        let stopped = status_from_runtime_state(id, &TunnelRuntimeState::Stopped, 0);
        assert!(!stopped.active);
        assert_eq!(stopped.status_label, "Stopped");

        let starting = status_from_runtime_state(id, &TunnelRuntimeState::Starting, 0);
        assert!(starting.active);
        assert_eq!(starting.status_label, "Starting");

        let active = status_from_runtime_state(
            id,
            &TunnelRuntimeState::Active {
                since: Utc::now(),
                active_conns: 3,
            },
            1024,
        );
        assert!(active.active);
        assert_eq!(active.active_conns, 3);
        assert_eq!(active.bytes_transferred, 1024);

        let reconnecting = status_from_runtime_state(
            id,
            &TunnelRuntimeState::Reconnecting {
                attempt: 2,
                next_retry_ms: 2000,
                last_error: "reset by peer".to_string(),
            },
            1024,
        );
        assert!(reconnecting.active);
        assert_eq!(reconnecting.status_label, "Reconnecting (#2)");
        assert_eq!(reconnecting.last_error.as_deref(), Some("reset by peer"));

        let failed = status_from_runtime_state(
            id,
            &TunnelRuntimeState::Failed {
                reason: "address already in use".to_string(),
                permanent: true,
            },
            0,
        );
        assert!(!failed.active);
        assert_eq!(failed.status_label, "Failed");
        assert_eq!(failed.last_error.as_deref(), Some("address already in use"));
    }

    #[test]
    fn rejects_invalid_tunnel_specs_on_start() {
        let manager = LiveTunnelManager::new(EventBus::new());
        let conn = Connection::new("prod".into(), "10.0.0.1".into(), "ops".into(), 22);
        let invalid = Tunnel::new(
            "bad-local".into(),
            conn.id,
            TunnelKind::Local,
            "127.0.0.1".into(),
            5432,
            None,
            None,
            true,
            None,
        );
        assert!(manager.start_tunnel(invalid, conn).is_err());
        assert!(!manager.is_active(Uuid::new_v4()));
    }

    #[test]
    fn sqlite_create_and_delete_saved_tunnel_roundtrip() {
        let dir = tempdir().expect("tempdir");
        let mut cfg = AppConfig::default_for_env("test");
        cfg.database_path = dir.path().join("tunnels.db");
        let db = Database::new(&cfg).expect("init db");

        let conn = Connection::new(
            "db-bastion".into(),
            "bastion.internal".into(),
            "admin".into(),
            22,
        );
        db.add_connection(&conn).expect("add connection");

        let created = create_saved_tunnel(
            &db,
            "pg-prod".into(),
            TunnelKind::Local,
            "127.0.0.1".into(),
            15432,
            Some("10.0.1.50".into()),
            Some(5432),
            conn.id,
        )
        .expect("create saved tunnel");

        let loaded = db
            .tunnel(&created.id.to_string())
            .expect("query tunnel")
            .expect("tunnel should exist");
        assert_eq!(loaded.name, "pg-prod");
        assert_eq!(loaded.bind_port, 15432);
        assert_eq!(loaded.remote_host.as_deref(), Some("10.0.1.50"));
        assert_eq!(loaded.remote_port, Some(5432));

        delete_saved_tunnel(&db, created.id).expect("delete saved tunnel");
        assert!(db.tunnel(&created.id.to_string()).unwrap().is_none());
        assert!(delete_saved_tunnel(&db, created.id).is_err());
    }

    #[test]
    fn tunnel_manager_revision_tracks_status_mutations() {
        let manager = LiveTunnelManager::new(EventBus::new());
        assert_eq!(manager.revision(), 0);
        let id = Uuid::new_v4();
        manager.stop_tunnel(id).expect("stop unknown tunnel ok");
        let rev1 = manager.revision();
        assert_eq!(rev1, 1);
        manager.stop_all();
        assert!(manager.revision() > rev1);
    }
}
