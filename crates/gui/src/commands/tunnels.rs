//! Managed SSH tunnels for the Desktop GUI.
//!
//! Owns the bounded [`TunnelRegistry`] (capped at [`MAX_ACTIVE_TUNNELS`]) and
//! exposes CRUD + lifecycle Tauri commands (`list_tunnels`, `save_tunnel`,
//! `delete_tunnel`, `start_tunnel`, `stop_tunnel`, `list_active_tunnels`).

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bayesian_ssh::config::{AppConfig, HostKeyPolicy};
use bayesian_ssh::models::{Connection, Tunnel, TunnelKind, TunnelRuntimeState};
use bayesian_ssh::services::auth::SSH_AUTH_SOCK;
use bayesian_ssh::services::transport::cloud::CloudTransport;
use bayesian_ssh::services::transport::{ForwardHandle, execute_with_fallback};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::io::AsyncReadExt;
use tokio::process::Command as TokioCommand;
use tokio::sync::oneshot;
use uuid::Uuid;

use super::{CommandError, open_db_and_config};

/// Maximum number of simultaneously active (or starting/reconnecting) tunnels.
pub const MAX_ACTIVE_TUNNELS: usize = 32;

/// Tauri event name emitted whenever a tunnel transitions runtime state.
pub const TUNNEL_STATUS_EVENT: &str = "tunnel-status";

/// Maximum duration to wait for active tunnels to shut down on application exit.
const SHUTDOWN_WAIT_TIMEOUT: Duration = Duration::from_secs(2);

/// Event payload and active-list entry describing a tunnel's runtime state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunnelStatusEvent {
    pub tunnel_id: Uuid,
    pub state: TunnelRuntimeState,
}

/// Request payload for `save_tunnel` (creates a new tunnel or updates an existing one).
#[derive(Debug, Clone, Deserialize)]
pub struct SaveTunnelPayload {
    pub id: Option<Uuid>,
    pub name: String,
    pub connection_id: Uuid,
    pub kind: TunnelKind,
    pub bind_host: String,
    pub bind_port: u16,
    pub remote_host: Option<String>,
    pub remote_port: Option<u16>,
    #[serde(default)]
    pub auto_reconnect: bool,
    pub description: Option<String>,
}

struct ActiveTunnelEntry {
    state: TunnelRuntimeState,
    handle: Option<ForwardHandle>,
}

/// Bounded in-process registry of running GUI tunnels.
#[derive(Clone)]
pub struct TunnelRegistry {
    max_active: usize,
    entries: Arc<Mutex<HashMap<Uuid, ActiveTunnelEntry>>>,
}

impl Default for TunnelRegistry {
    fn default() -> Self {
        Self::with_cap(MAX_ACTIVE_TUNNELS)
    }
}

impl TunnelRegistry {
    pub fn with_cap(max_active: usize) -> Self {
        Self {
            max_active,
            entries: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, ActiveTunnelEntry>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn is_live_state(state: &TunnelRuntimeState) -> bool {
        matches!(
            state,
            TunnelRuntimeState::Starting
                | TunnelRuntimeState::Active { .. }
                | TunnelRuntimeState::Reconnecting { .. }
        )
    }

    /// Number of currently starting, active, or reconnecting tunnels.
    #[cfg(test)]
    pub fn active_count(&self) -> usize {
        self.lock()
            .values()
            .filter(|e| Self::is_live_state(&e.state))
            .count()
    }

    /// Atomically reserve a slot in the registry before dialing a tunnel.
    pub fn try_reserve(&self, tunnel_id: Uuid) -> Result<TunnelRuntimeState, CommandError> {
        let mut map = self.lock();
        if let Some(existing) = map.get(&tunnel_id)
            && Self::is_live_state(&existing.state)
        {
            return Err(CommandError::from("Tunnel is already active or starting."));
        }
        let live_count = map
            .values()
            .filter(|e| Self::is_live_state(&e.state))
            .count();
        if live_count >= self.max_active {
            return Err(CommandError::from(format!(
                "Maximum concurrent active tunnels reached ({}). Stop an active tunnel first.",
                self.max_active
            )));
        }
        let state = TunnelRuntimeState::Starting;
        map.insert(
            tunnel_id,
            ActiveTunnelEntry {
                state: state.clone(),
                handle: None,
            },
        );
        Ok(state)
    }

    /// Promote a reserved tunnel slot to `Active` and store its live handle.
    pub fn set_active(&self, tunnel_id: Uuid, handle: ForwardHandle) -> TunnelRuntimeState {
        let state = TunnelRuntimeState::Active {
            since: Utc::now(),
            active_conns: 0,
        };
        let mut map = self.lock();
        map.insert(
            tunnel_id,
            ActiveTunnelEntry {
                state: state.clone(),
                handle: Some(handle),
            },
        );
        state
    }

    /// Record a tunnel failure and drop any live handle so the cap slot is freed.
    pub fn set_failed(
        &self,
        tunnel_id: Uuid,
        reason: String,
        permanent: bool,
    ) -> TunnelRuntimeState {
        let state = TunnelRuntimeState::Failed { reason, permanent };
        let mut map = self.lock();
        map.insert(
            tunnel_id,
            ActiveTunnelEntry {
                state: state.clone(),
                handle: None,
            },
        );
        state
    }

    /// Remove a tunnel from the registry and return its handle (if still live).
    pub fn remove(&self, tunnel_id: Uuid) -> Option<ForwardHandle> {
        self.lock()
            .remove(&tunnel_id)
            .and_then(|entry| entry.handle)
    }

    /// Return all tracked non-stopped tunnel states.
    pub fn list_active(&self) -> Vec<TunnelStatusEvent> {
        let mut out: Vec<TunnelStatusEvent> = self
            .lock()
            .iter()
            .filter(|(_, entry)| !matches!(entry.state, TunnelRuntimeState::Stopped))
            .map(|(tunnel_id, entry)| TunnelStatusEvent {
                tunnel_id: *tunnel_id,
                state: entry.state.clone(),
            })
            .collect();
        out.sort_by_key(|item| item.tunnel_id);
        out
    }

    /// Drain all active handles from the registry for shutdown.
    fn drain_handles(&self) -> Vec<(Uuid, ForwardHandle)> {
        let mut map = self.lock();
        map.drain()
            .filter_map(|(id, entry)| entry.handle.map(|handle| (id, handle)))
            .collect()
    }

    /// Cancel all active tunnels asynchronously and return their IDs after teardown.
    pub async fn stop_all_async(&self) -> Vec<Uuid> {
        let handles = self.drain_handles();
        let ids: Vec<Uuid> = handles.iter().map(|(id, _)| *id).collect();
        let cancel_all = futures::future::join_all(handles.into_iter().map(|(_, h)| h.cancel()));
        let _ = tokio::time::timeout(SHUTDOWN_WAIT_TIMEOUT, cancel_all).await;
        ids
    }
}

/// Synchronously stop every active tunnel tracked by `app`'s [`TunnelRegistry`].
///
/// Safe to call during Tauri `RunEvent::Exit` or tray quit handlers regardless
/// of whether the caller is on the main thread or a Tokio worker thread.
pub fn stop_all_tunnels(app: &AppHandle) {
    let Some(registry) = app.try_state::<TunnelRegistry>() else {
        return;
    };
    let registry = registry.inner().clone();
    let app_clone = app.clone();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<Vec<Uuid>>();
    tauri::async_runtime::spawn(async move {
        let ids = registry.stop_all_async().await;
        let _ = done_tx.send(ids);
    });
    if let Ok(ids) = done_rx.recv_timeout(SHUTDOWN_WAIT_TIMEOUT + Duration::from_millis(250)) {
        for tunnel_id in ids {
            emit_status(&app_clone, tunnel_id, TunnelRuntimeState::Stopped);
        }
    }
}

fn emit_status(app: &AppHandle, tunnel_id: Uuid, state: TunnelRuntimeState) {
    let _ = app.emit(TUNNEL_STATUS_EVENT, TunnelStatusEvent { tunnel_id, state });
}

fn friendly_tunnel_db_error(e: impl std::fmt::Display) -> CommandError {
    let msg = e.to_string();
    if msg.contains("UNIQUE constraint failed") {
        "A tunnel with this name already exists.".into()
    } else if msg.contains("FOREIGN KEY constraint failed") {
        "Selected host connection does not exist.".into()
    } else {
        msg.into()
    }
}

fn validate_host_field(label: &str, raw: &str) -> Result<String, CommandError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CommandError::from(format!("{label} cannot be empty.")));
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(CommandError::from(format!(
            "{label} cannot contain whitespace or control characters."
        )));
    }
    if trimmed.starts_with('-') {
        return Err(CommandError::from(format!(
            "{label} cannot start with '-'."
        )));
    }
    Ok(trimmed.to_string())
}

fn validate_payload(payload: SaveTunnelPayload) -> Result<SaveTunnelPayload, CommandError> {
    let name = payload.name.trim().to_string();
    if name.is_empty() {
        return Err(CommandError::from("Tunnel name cannot be empty."));
    }
    if name.chars().any(char::is_control) {
        return Err(CommandError::from(
            "Tunnel name cannot contain control characters.",
        ));
    }

    let bind_host = validate_host_field("Bind host", &payload.bind_host)?;
    if payload.bind_port == 0 {
        return Err(CommandError::from("Bind port must be between 1 and 65535."));
    }

    let (remote_host, remote_port) = match payload.kind {
        TunnelKind::Dynamic => (None, None),
        TunnelKind::Local | TunnelKind::Remote => {
            let rh = payload
                .remote_host
                .as_deref()
                .ok_or_else(|| CommandError::from("Target host is required."))?;
            let rh = validate_host_field("Target host", rh)?;
            let rp = payload
                .remote_port
                .filter(|&p| p > 0)
                .ok_or_else(|| CommandError::from("Target port must be between 1 and 65535."))?;
            (Some(rh), Some(rp))
        }
    };

    let description = payload
        .description
        .map(|d| d.trim().to_string())
        .filter(|d| !d.is_empty());

    Ok(SaveTunnelPayload {
        id: payload.id,
        name,
        connection_id: payload.connection_id,
        kind: payload.kind,
        bind_host,
        bind_port: payload.bind_port,
        remote_host,
        remote_port,
        auto_reconnect: payload.auto_reconnect,
        description,
    })
}

fn format_ssh_host(host: &str) -> String {
    let stripped = host.trim_matches(['[', ']']);
    if stripped.contains(':') {
        format!("[{stripped}]")
    } else {
        stripped.to_string()
    }
}

fn ssh_strict_host_key_value(policy: &str) -> &'static str {
    match HostKeyPolicy::from_config(policy) {
        HostKeyPolicy::Strict => "yes",
        HostKeyPolicy::AcceptNew => "accept-new",
        HostKeyPolicy::Off => "no",
    }
}

/// Build the `ssh -N -o ExitOnForwardFailure=yes -R ...` argv for remote forwarding.
///
/// Designed as a self-contained helper ready for a 1-line swap to `TunnelSupervisor`
/// once Track 1A merges.
fn build_remote_forward_argv(
    conn: &Connection,
    bind_host: &str,
    bind_port: u16,
    local_host: &str,
    local_port: u16,
    shkc: &str,
) -> Vec<String> {
    let mut argv: Vec<String> = vec!["ssh".into()];
    if conn.use_kerberos {
        argv.push("-K".into());
    }
    if let Some(key) = &conn.key_path {
        argv.push("-i".into());
        argv.push(key.clone());
    }
    argv.push("-o".into());
    argv.push(format!(
        "StrictHostKeyChecking={}",
        ssh_strict_host_key_value(shkc)
    ));
    argv.push("-o".into());
    argv.push("ExitOnForwardFailure=yes".into());
    if let Some(bastion) = &conn.bastion {
        if let Some(cloud) = CloudTransport::parse(bastion) {
            argv.push("-o".into());
            argv.push(format!(
                "ProxyCommand={}",
                cloud.proxy_command(&conn.host, conn.port)
            ));
        } else {
            let bu = conn.bastion_user.as_deref().unwrap_or(&conn.user);
            argv.push("-J".into());
            argv.push(format!("{bu}@{bastion}"));
        }
    }
    argv.push("-p".into());
    argv.push(conn.port.to_string());
    argv.push("-R".into());
    argv.push(format!(
        "{}:{bind_port}:{}:{local_port}",
        format_ssh_host(bind_host),
        format_ssh_host(local_host),
    ));
    argv.push("-N".into());
    argv.push("--".into());
    argv.push(format!("{}@{}", conn.user, conn.host));
    argv
}

async fn spawn_remote_forward(
    conn: &Connection,
    cfg: &AppConfig,
    tunnel: &Tunnel,
    local_target: (&str, u16),
    app: AppHandle,
    registry: TunnelRegistry,
) -> Result<ForwardHandle, CommandError> {
    let tunnel_id = tunnel.id;
    let argv = build_remote_forward_argv(
        conn,
        &tunnel.bind_host,
        tunnel.bind_port,
        local_target.0,
        local_target.1,
        &cfg.transport.strict_host_key_checking,
    );
    let (cmd_name, args) = argv
        .split_first()
        .ok_or_else(|| CommandError::from("Empty ssh argv for remote tunnel"))?;

    let mut cmd = TokioCommand::new(cmd_name);
    if let Some(sock) = cfg.auth.agent_socket.as_deref() {
        cmd.env(SSH_AUTH_SOCK, sock);
    }
    if let Ok(extra_env) = bayesian_ssh::services::credentials::askpass_env(cfg, conn, false) {
        for (key, value) in extra_env {
            cmd.env(key, value);
        }
    }
    let mut child = cmd
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| CommandError::from(format!("Failed to start ssh remote forward: {e}")))?;

    let mut stderr = child.stderr.take();
    let (cancel_tx, cancel_rx) = oneshot::channel::<()>();

    let task = tokio::spawn(async move {
        tokio::select! {
            _ = cancel_rx => {
                let _ = child.kill().await;
                let _ = child.wait().await;
            }
            status = child.wait() => {
                let mut err_buf = Vec::new();
                if let Some(mut err_pipe) = stderr.take() {
                    let _ = err_pipe.read_to_end(&mut err_buf).await;
                }
                let detail = String::from_utf8_lossy(&err_buf).trim().to_string();
                let reason = if !detail.is_empty() {
                    detail
                } else {
                    match status {
                        Ok(s) => format!("Remote tunnel exited ({s})"),
                        Err(e) => format!("Remote tunnel wait failed: {e}"),
                    }
                };
                let failed = registry.set_failed(tunnel_id, reason, true);
                emit_status(&app, tunnel_id, failed);
            }
        }
    });

    Ok(ForwardHandle::new(task, cancel_tx))
}

#[tauri::command]
pub async fn list_tunnels() -> Result<Vec<Tunnel>, CommandError> {
    tokio::task::spawn_blocking(move || {
        let (db, _cfg) = open_db_and_config()?;
        db.list_tunnels().map_err(friendly_tunnel_db_error)
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))?
}

#[tauri::command]
pub async fn save_tunnel(payload: SaveTunnelPayload) -> Result<Tunnel, CommandError> {
    let payload = validate_payload(payload)?;
    tokio::task::spawn_blocking(move || {
        let (db, _cfg) = open_db_and_config()?;
        let conn_key = payload.connection_id.to_string();
        if db
            .connection(&conn_key)
            .map_err(friendly_tunnel_db_error)?
            .is_none()
        {
            return Err(CommandError::from("Selected host connection not found."));
        }

        if let Some(id) = payload.id
            && let Some(mut existing) = db
                .tunnel(&id.to_string())
                .map_err(friendly_tunnel_db_error)?
        {
            existing.name = payload.name;
            existing.connection_id = payload.connection_id;
            existing.kind = payload.kind;
            existing.bind_host = payload.bind_host;
            existing.bind_port = payload.bind_port;
            existing.remote_host = payload.remote_host;
            existing.remote_port = payload.remote_port;
            existing.auto_reconnect = payload.auto_reconnect;
            existing.description = payload.description;
            existing.updated_at = Utc::now();
            db.update_tunnel(&existing)
                .map_err(friendly_tunnel_db_error)?;
            return Ok(existing);
        }

        let tunnel = Tunnel::new(
            payload.name,
            payload.connection_id,
            payload.kind,
            payload.bind_host,
            payload.bind_port,
            payload.remote_host,
            payload.remote_port,
            payload.auto_reconnect,
            payload.description,
        );
        db.add_tunnel(&tunnel).map_err(friendly_tunnel_db_error)?;
        Ok(tunnel)
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))?
}

#[tauri::command]
pub async fn delete_tunnel(
    id: String,
    app: AppHandle,
    registry: State<'_, TunnelRegistry>,
) -> Result<(), CommandError> {
    let id_for_db = id.clone();
    let existing = tokio::task::spawn_blocking(move || {
        let (db, _cfg) = open_db_and_config()?;
        db.tunnel(&id_for_db).map_err(friendly_tunnel_db_error)
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))??;

    if let Some(tunnel) = existing {
        if let Some(handle) = registry.remove(tunnel.id) {
            handle.cancel().await;
            emit_status(&app, tunnel.id, TunnelRuntimeState::Stopped);
        }
        let tid = tunnel.id.to_string();
        tokio::task::spawn_blocking(move || {
            let (db, _cfg) = open_db_and_config()?;
            db.remove_tunnel(&tid).map_err(friendly_tunnel_db_error)?;
            Ok::<(), CommandError>(())
        })
        .await
        .map_err(|e| CommandError::from(format!("Background task failed: {e}")))??;
        return Ok(());
    }

    Err(CommandError::from("Tunnel not found."))
}

#[tauri::command]
pub async fn start_tunnel(
    id: String,
    app: AppHandle,
    registry: State<'_, TunnelRegistry>,
) -> Result<TunnelStatusEvent, CommandError> {
    let (tunnel, conn, cfg) = tokio::task::spawn_blocking(move || {
        let (db, cfg) = open_db_and_config()?;
        let tunnel = db
            .tunnel(&id)
            .map_err(friendly_tunnel_db_error)?
            .ok_or_else(|| CommandError::from("Tunnel not found."))?;
        let conn = db
            .connection(&tunnel.connection_id.to_string())
            .map_err(friendly_tunnel_db_error)?
            .ok_or_else(|| CommandError::from("Target host connection not found."))?;
        if conn.pending_change.is_some() {
            return Err(bayesian_ssh::services::pending::refusal(&conn).into());
        }
        Ok::<(Tunnel, Connection, AppConfig), CommandError>((tunnel, conn, cfg))
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))??;

    let starting = registry.try_reserve(tunnel.id)?;
    emit_status(&app, tunnel.id, starting);

    let start_result: Result<ForwardHandle, CommandError> = match tunnel.kind {
        TunnelKind::Local => {
            let Some(remote_host) = tunnel.remote_host.clone() else {
                let err = "Local tunnel is missing remote_host.".to_string();
                let failed = registry.set_failed(tunnel.id, err.clone(), true);
                emit_status(&app, tunnel.id, failed);
                return Err(CommandError::from(err));
            };
            let Some(remote_port) = tunnel.remote_port else {
                let err = "Local tunnel is missing remote_port.".to_string();
                let failed = registry.set_failed(tunnel.id, err.clone(), true);
                emit_status(&app, tunnel.id, failed);
                return Err(CommandError::from(err));
            };
            let bind_host = tunnel.bind_host.clone();
            let bind_port = tunnel.bind_port;
            execute_with_fallback(&conn, &cfg, |transport| {
                let conn = conn.clone();
                let bind_host = bind_host.clone();
                let remote_host = remote_host.clone();
                Box::pin(async move {
                    transport
                        .forward_local(&conn, &bind_host, bind_port, &remote_host, remote_port)
                        .await
                })
            })
            .await
            .map_err(|e| CommandError::from(e.to_string()))
        }
        TunnelKind::Dynamic => {
            let bind_host = tunnel.bind_host.clone();
            let bind_port = tunnel.bind_port;
            execute_with_fallback(&conn, &cfg, |transport| {
                let conn = conn.clone();
                let bind_host = bind_host.clone();
                Box::pin(async move {
                    transport
                        .forward_dynamic(&conn, &bind_host, bind_port)
                        .await
                })
            })
            .await
            .map_err(|e| CommandError::from(e.to_string()))
        }
        TunnelKind::Remote => {
            let Some(local_host) = tunnel.remote_host.clone() else {
                let err = "Remote tunnel is missing local target host.".to_string();
                let failed = registry.set_failed(tunnel.id, err.clone(), true);
                emit_status(&app, tunnel.id, failed);
                return Err(CommandError::from(err));
            };
            let Some(local_port) = tunnel.remote_port else {
                let err = "Remote tunnel is missing local target port.".to_string();
                let failed = registry.set_failed(tunnel.id, err.clone(), true);
                emit_status(&app, tunnel.id, failed);
                return Err(CommandError::from(err));
            };
            spawn_remote_forward(
                &conn,
                &cfg,
                &tunnel,
                (&local_host, local_port),
                app.clone(),
                registry.inner().clone(),
            )
            .await
        }
    };

    match start_result {
        Ok(handle) => {
            let state = registry.set_active(tunnel.id, handle);
            emit_status(&app, tunnel.id, state.clone());
            Ok(TunnelStatusEvent {
                tunnel_id: tunnel.id,
                state,
            })
        }
        Err(err) => {
            let reason = err.to_string();
            let failed = registry.set_failed(tunnel.id, reason.clone(), true);
            emit_status(&app, tunnel.id, failed);
            Err(CommandError::from(reason))
        }
    }
}

#[tauri::command]
pub async fn stop_tunnel(
    id: String,
    app: AppHandle,
    registry: State<'_, TunnelRegistry>,
) -> Result<TunnelStatusEvent, CommandError> {
    let tunnel_id = if let Ok(uuid) = Uuid::parse_str(&id) {
        uuid
    } else {
        let lookup = id.clone();
        tokio::task::spawn_blocking(move || {
            let (db, _cfg) = open_db_and_config()?;
            db.tunnel(&lookup)
                .map_err(friendly_tunnel_db_error)?
                .map(|t| t.id)
                .ok_or_else(|| CommandError::from("Tunnel not found."))
        })
        .await
        .map_err(|e| CommandError::from(format!("Background task failed: {e}")))??
    };

    if let Some(handle) = registry.remove(tunnel_id) {
        handle.cancel().await;
    }

    let state = TunnelRuntimeState::Stopped;
    emit_status(&app, tunnel_id, state.clone());
    Ok(TunnelStatusEvent { tunnel_id, state })
}

#[tauri::command]
pub async fn list_active_tunnels(
    registry: State<'_, TunnelRegistry>,
) -> Result<Vec<TunnelStatusEvent>, CommandError> {
    Ok(registry.list_active())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn registry_enforces_cap_of_32_and_recovers_after_release() {
        let registry = TunnelRegistry::default();
        let mut ids = Vec::with_capacity(MAX_ACTIVE_TUNNELS);

        for _ in 0..MAX_ACTIVE_TUNNELS {
            let id = Uuid::new_v4();
            let state = registry.try_reserve(id).expect("slot should be available");
            assert_eq!(state, TunnelRuntimeState::Starting);
            ids.push(id);
        }
        assert_eq!(registry.active_count(), MAX_ACTIVE_TUNNELS);

        // 33rd tunnel must be refused with a clear cap error.
        let extra = Uuid::new_v4();
        let err = registry
            .try_reserve(extra)
            .expect_err("33rd active tunnel must fail");
        assert!(
            err.to_string().contains("32"),
            "error should mention cap 32, got: {err}"
        );

        // Duplicate start of an already-reserved tunnel is rejected.
        assert!(registry.try_reserve(ids[0]).is_err());

        // Marking one tunnel Failed frees its active cap slot.
        let failed = registry.set_failed(ids[0], "bind failed".into(), true);
        assert!(matches!(failed, TunnelRuntimeState::Failed { .. }));
        assert_eq!(registry.active_count(), MAX_ACTIVE_TUNNELS - 1);

        // Now reserving the 33rd tunnel succeeds.
        assert_eq!(
            registry
                .try_reserve(extra)
                .expect("slot freed after failure"),
            TunnelRuntimeState::Starting
        );
        assert_eq!(registry.active_count(), MAX_ACTIVE_TUNNELS);

        // Removing a tunnel frees its slot as well.
        let _ = registry.remove(extra);
        assert_eq!(registry.active_count(), MAX_ACTIVE_TUNNELS - 1);
    }

    #[test]
    fn tunnel_status_event_serialization_matches_frontend_contract() {
        let tunnel_id = Uuid::parse_str("11111111-2222-3333-4444-555555555555").unwrap();
        let since = Utc.with_ymd_and_hms(2026, 11, 28, 20, 0, 0).unwrap();

        let cases = vec![
            (
                TunnelRuntimeState::Stopped,
                serde_json::json!({
                    "tunnel_id": "11111111-2222-3333-4444-555555555555",
                    "state": { "state": "stopped" }
                }),
            ),
            (
                TunnelRuntimeState::Starting,
                serde_json::json!({
                    "tunnel_id": "11111111-2222-3333-4444-555555555555",
                    "state": { "state": "starting" }
                }),
            ),
            (
                TunnelRuntimeState::Active {
                    since,
                    active_conns: 3,
                },
                serde_json::json!({
                    "tunnel_id": "11111111-2222-3333-4444-555555555555",
                    "state": {
                        "state": "active",
                        "since": "2026-11-28T20:00:00Z",
                        "active_conns": 3
                    }
                }),
            ),
            (
                TunnelRuntimeState::Reconnecting {
                    attempt: 2,
                    next_retry_ms: 4000,
                    last_error: "connection reset".into(),
                },
                serde_json::json!({
                    "tunnel_id": "11111111-2222-3333-4444-555555555555",
                    "state": {
                        "state": "reconnecting",
                        "attempt": 2,
                        "next_retry_ms": 4000,
                        "last_error": "connection reset"
                    }
                }),
            ),
            (
                TunnelRuntimeState::Failed {
                    reason: "address in use".into(),
                    permanent: true,
                },
                serde_json::json!({
                    "tunnel_id": "11111111-2222-3333-4444-555555555555",
                    "state": {
                        "state": "failed",
                        "reason": "address in use",
                        "permanent": true
                    }
                }),
            ),
        ];

        for (state, expected_json) in cases {
            let evt = TunnelStatusEvent {
                tunnel_id,
                state: state.clone(),
            };
            let actual = serde_json::to_value(&evt).unwrap();
            assert_eq!(actual, expected_json);
            let round_trip: TunnelStatusEvent = serde_json::from_value(actual).unwrap();
            assert_eq!(round_trip, evt);
        }
    }

    #[test]
    fn remote_forward_argv_includes_exit_on_forward_failure_and_separator() {
        let mut conn = Connection::new(
            "staging".into(),
            "staging.example.com".into(),
            "ubuntu".into(),
            2222,
        );
        conn.bastion = Some("jump.corp".into());
        conn.bastion_user = Some("bastion".into());
        conn.use_kerberos = true;
        conn.key_path = Some("/home/u/.ssh/id_ed25519".into());

        let argv = build_remote_forward_argv(&conn, "0.0.0.0", 9000, "127.0.0.1", 3000, "strict");
        assert_eq!(
            argv,
            vec![
                "ssh",
                "-K",
                "-i",
                "/home/u/.ssh/id_ed25519",
                "-o",
                "StrictHostKeyChecking=yes",
                "-o",
                "ExitOnForwardFailure=yes",
                "-J",
                "bastion@jump.corp",
                "-p",
                "2222",
                "-R",
                "0.0.0.0:9000:127.0.0.1:3000",
                "-N",
                "--",
                "ubuntu@staging.example.com",
            ]
        );
    }

    #[test]
    fn payload_validation_handles_dynamic_and_rejects_invalid_inputs() {
        let conn_id = Uuid::new_v4();
        let dyn_payload = SaveTunnelPayload {
            id: None,
            name: "  socks  ".into(),
            connection_id: conn_id,
            kind: TunnelKind::Dynamic,
            bind_host: " 127.0.0.1 ".into(),
            bind_port: 1080,
            remote_host: Some("ignored".into()),
            remote_port: Some(80),
            auto_reconnect: true,
            description: Some("  proxy  ".into()),
        };
        let valid = validate_payload(dyn_payload).unwrap();
        assert_eq!(valid.name, "socks");
        assert_eq!(valid.bind_host, "127.0.0.1");
        assert_eq!(valid.remote_host, None);
        assert_eq!(valid.remote_port, None);
        assert_eq!(valid.description.as_deref(), Some("proxy"));

        let missing_remote = SaveTunnelPayload {
            id: None,
            name: "pg".into(),
            connection_id: conn_id,
            kind: TunnelKind::Local,
            bind_host: "127.0.0.1".into(),
            bind_port: 5432,
            remote_host: None,
            remote_port: Some(5432),
            auto_reconnect: false,
            description: None,
        };
        assert!(validate_payload(missing_remote).is_err());

        let zero_port = SaveTunnelPayload {
            id: None,
            name: "bad".into(),
            connection_id: conn_id,
            kind: TunnelKind::Dynamic,
            bind_host: "127.0.0.1".into(),
            bind_port: 0,
            remote_host: None,
            remote_port: None,
            auto_reconnect: false,
            description: None,
        };
        assert!(validate_payload(zero_port).is_err());
    }

    #[tokio::test]
    async fn stop_all_async_cancels_every_registered_handle() {
        let registry = TunnelRegistry::default();
        let id = Uuid::new_v4();
        registry.try_reserve(id).unwrap();

        let (cancel_tx, cancel_rx) = oneshot::channel();
        let (stopped_tx, stopped_rx) = oneshot::channel();
        let task = tokio::spawn(async move {
            let _ = cancel_rx.await;
            let _ = stopped_tx.send(true);
        });
        registry.set_active(id, ForwardHandle::new(task, cancel_tx));
        assert_eq!(registry.active_count(), 1);

        let stopped = registry.stop_all_async().await;
        assert_eq!(stopped, vec![id]);
        assert_eq!(registry.active_count(), 0);
        assert!(stopped_rx.await.unwrap());
    }
}
