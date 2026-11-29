use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Result, bail};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use uuid::Uuid;

use super::runner::supervise_loop;
use super::{SupervisorConfig, TunnelTransport};
use crate::config::AppConfig;
use crate::models::{Connection, Tunnel, TunnelRuntimeState};
use crate::services::transport::SshTransport;

/// Live handle to one supervised tunnel task.
///
/// Dropping a `SupervisedTunnel` signals the supervisor to stop and tear down its
/// `ForwardHandle`, but callers should await [`Self::stop`] whenever possible so
/// `ForwardHandle::cancel().await` finishes before process exit.
pub struct SupervisedTunnel {
    tunnel_id: Uuid,
    tunnel_name: String,
    state_rx: watch::Receiver<TunnelRuntimeState>,
    stop_tx: watch::Sender<bool>,
    task: Option<JoinHandle<()>>,
}

impl SupervisedTunnel {
    pub fn id(&self) -> Uuid {
        self.tunnel_id
    }

    pub fn name(&self) -> &str {
        &self.tunnel_name
    }

    /// Snapshot of the tunnel's current [`TunnelRuntimeState`].
    pub fn state(&self) -> TunnelRuntimeState {
        self.state_rx.borrow().clone()
    }

    /// Subscribe to live state transitions for this tunnel.
    pub fn subscribe(&self) -> watch::Receiver<TunnelRuntimeState> {
        self.state_rx.clone()
    }

    /// True once the supervisor loop has exited (stopped or failed).
    pub fn is_finished(&self) -> bool {
        self.task
            .as_ref()
            .is_none_or(tokio::task::JoinHandle::is_finished)
    }

    /// Signal the supervisor to shut down without waiting for completion.
    pub fn request_stop(&self) {
        let _ = self.stop_tx.send(true);
    }

    /// Signal cancellation and await full teardown (including `ForwardHandle::cancel().await`).
    pub async fn stop(mut self) {
        let _ = self.stop_tx.send(true);
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }

    /// Wait until the supervisor task exits on its own (for example on permanent failure).
    pub async fn wait(mut self) {
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for SupervisedTunnel {
    fn drop(&mut self) {
        let _ = self.stop_tx.send(true);
    }
}

/// In-process async supervisor driving one or more [`Tunnel`] instances.
pub struct TunnelSupervisor {
    transport: TunnelTransport,
    config: SupervisorConfig,
    tunnels: HashMap<Uuid, SupervisedTunnel>,
}

impl TunnelSupervisor {
    /// Create a supervisor backed by `execute_with_fallback` and the default backoff policy.
    pub fn new(app_config: AppConfig) -> Self {
        Self {
            transport: TunnelTransport::Auto(Arc::new(app_config)),
            config: SupervisorConfig::default(),
            tunnels: HashMap::new(),
        }
    }

    /// Create a supervisor backed by a specific [`SshTransport`] (e.g. test fakes).
    pub fn with_transport(transport: Arc<dyn SshTransport>) -> Self {
        Self {
            transport: TunnelTransport::Fixed(transport),
            config: SupervisorConfig::default(),
            tunnels: HashMap::new(),
        }
    }

    /// Override backoff and polling settings.
    pub fn with_config(mut self, config: SupervisorConfig) -> Self {
        self.config = config;
        self
    }

    /// Spawn a standalone [`SupervisedTunnel`] without registering it in `self`.
    pub fn spawn(&self, tunnel: Tunnel, connection: Connection) -> SupervisedTunnel {
        spawn_supervised(
            self.transport.clone(),
            self.config.clone(),
            tunnel,
            connection,
        )
    }

    /// Start supervising `tunnel` inside this supervisor's managed map.
    ///
    /// Fails if a running supervisor for the same `tunnel.id` already exists.
    pub fn start(
        &mut self,
        tunnel: Tunnel,
        connection: Connection,
    ) -> Result<watch::Receiver<TunnelRuntimeState>> {
        if let Some(existing) = self.tunnels.get(&tunnel.id)
            && !existing.is_finished()
        {
            bail!(
                "tunnel '{}' ({}) is already running",
                tunnel.name,
                tunnel.id
            );
        }
        let id = tunnel.id;
        let supervised = self.spawn(tunnel, connection);
        let rx = supervised.subscribe();
        self.tunnels.insert(id, supervised);
        Ok(rx)
    }

    /// Snapshot the current state of a managed tunnel.
    pub fn state(&self, tunnel_id: &Uuid) -> Option<TunnelRuntimeState> {
        self.tunnels.get(tunnel_id).map(SupervisedTunnel::state)
    }

    /// Snapshot the current states of all managed tunnels.
    pub fn states(&self) -> HashMap<Uuid, TunnelRuntimeState> {
        self.tunnels
            .iter()
            .map(|(id, t)| (*id, t.state()))
            .collect()
    }

    /// Subscribe to state updates for a managed tunnel.
    pub fn subscribe(&self, tunnel_id: &Uuid) -> Option<watch::Receiver<TunnelRuntimeState>> {
        self.tunnels.get(tunnel_id).map(SupervisedTunnel::subscribe)
    }

    /// Number of managed tunnels whose supervisor tasks have not finished.
    pub fn running_count(&self) -> usize {
        self.tunnels.values().filter(|t| !t.is_finished()).count()
    }

    /// Stop a single managed tunnel and await clean `ForwardHandle::cancel` teardown.
    pub async fn stop(&mut self, tunnel_id: &Uuid) -> bool {
        let Some(supervised) = self.tunnels.remove(tunnel_id) else {
            return false;
        };
        supervised.stop().await;
        true
    }

    /// Stop all managed tunnels concurrently and await clean teardown of every handle.
    pub async fn stop_all(&mut self) {
        let drained: Vec<SupervisedTunnel> = self.tunnels.drain().map(|(_, t)| t).collect();
        for t in &drained {
            t.request_stop();
        }
        for t in drained {
            t.stop().await;
        }
    }
}

fn spawn_supervised(
    transport: TunnelTransport,
    config: SupervisorConfig,
    tunnel: Tunnel,
    connection: Connection,
) -> SupervisedTunnel {
    let tunnel_id = tunnel.id;
    let tunnel_name = tunnel.name.clone();
    let (state_tx, state_rx) = watch::channel(TunnelRuntimeState::Starting);
    let (stop_tx, stop_rx) = watch::channel(false);

    let task = tokio::spawn(supervise_loop(
        transport, config, tunnel, connection, state_tx, stop_rx,
    ));

    SupervisedTunnel {
        tunnel_id,
        tunnel_name,
        state_rx,
        stop_tx,
        task: Some(task),
    }
}
