//! In-process async supervisor for managed SSH tunnels (`-L`, `-R`, `-D`).
//!
//! Drives saved or ad-hoc [`Tunnel`] definitions over [`SshTransport`] /
//! [`execute_with_fallback`] with:
//! - explicit [`TunnelRuntimeState`] transitions over a `tokio::sync::watch` channel,
//! - bounded exponential backoff (`1s -> 2s -> 4s -> ... -> 30s`) on transient errors
//!   when `auto_reconnect` is enabled,
//! - immediate fail-fast on permanent errors (`EADDRINUSE`, auth failure, host-key mismatch),
//! - deterministic teardown guaranteeing [`ForwardHandle::cancel`] completes on stop.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, bail};
use chrono::Utc;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tracing::{debug, info, warn};
use uuid::Uuid;

use crate::config::AppConfig;
use crate::models::{Connection, Tunnel, TunnelKind, TunnelRuntimeState};
use crate::services::transport::{
    ForwardHandle, SshTransport, TransportError, execute_with_fallback,
};

/// Default initial backoff delay for reconnecting tunnels (`1s`).
pub const DEFAULT_INITIAL_BACKOFF: Duration = Duration::from_secs(1);
/// Default maximum backoff delay for reconnecting tunnels (`30s`).
pub const DEFAULT_MAX_BACKOFF: Duration = Duration::from_secs(30);
/// Minimum active duration before a subsequent drop resets the backoff attempt counter.
pub const DEFAULT_STABLE_AFTER: Duration = Duration::from_secs(10);
/// Default polling cadence for refreshing `active_conns` while a tunnel is active.
pub const DEFAULT_METRICS_POLL_INTERVAL: Duration = Duration::from_secs(2);

/// Bounded exponential backoff schedule (`initial * 2^(attempt - 1)`, capped at `max`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackoffPolicy {
    pub initial: Duration,
    pub max: Duration,
}

impl Default for BackoffPolicy {
    fn default() -> Self {
        Self {
            initial: DEFAULT_INITIAL_BACKOFF,
            max: DEFAULT_MAX_BACKOFF,
        }
    }
}

impl BackoffPolicy {
    /// Compute the backoff delay for a 1-based reconnect attempt.
    pub fn delay_for_attempt(&self, attempt: u32) -> Duration {
        let shift = attempt.saturating_sub(1).min(30);
        let mult = 1u32.checked_shl(shift).unwrap_or(u32::MAX);
        self.initial.saturating_mul(mult).min(self.max)
    }
}

/// Tuning knobs for [`TunnelSupervisor`].
#[derive(Debug, Clone)]
pub struct SupervisorConfig {
    pub backoff: BackoffPolicy,
    /// Minimum time a tunnel must stay `Active` before resetting its backoff counter.
    pub stable_after: Duration,
    /// How frequently to sample `ForwardHandle::active_conns()` while active.
    pub metrics_poll_interval: Duration,
}

impl Default for SupervisorConfig {
    fn default() -> Self {
        Self {
            backoff: BackoffPolicy::default(),
            stable_after: DEFAULT_STABLE_AFTER,
            metrics_poll_interval: DEFAULT_METRICS_POLL_INTERVAL,
        }
    }
}

/// How [`TunnelSupervisor`] opens each underlying SSH forward handle.
#[derive(Clone)]
pub enum TunnelTransport {
    /// Dispatch through [`execute_with_fallback`] (native `russh` with `subprocess` fallback).
    Auto(Arc<AppConfig>),
    /// Drive a fixed [`SshTransport`] directly (useful for tests and custom callers).
    Fixed(Arc<dyn SshTransport>),
}

/// Permanent-error message fragments that must fail fast rather than trigger reconnect loops.
const PERMANENT_ERROR_FRAGMENTS: &[&str] = &[
    // Local / remote bind failures (EADDRINUSE, EACCES, EADDRNOTAVAIL, sshd refusal)
    "address already in use",
    "eaddrinuse",
    "cannot assign requested address",
    "eaddrnotavail",
    "cannot listen to port",
    "could not request local forwarding",
    "remote port forwarding failed",
    "request denied",
    "administratively prohibited",
    // Authentication failures
    "authentication failed",
    "permission denied",
    "needs interactive auth",
    "kerberos login failed",
    "no more authentication methods",
    "too many authentication failures",
    "refused the login",
    "bad permissions",
    // Host-key verification failures
    "host key verification failed",
    "host key changed",
    "remote host identification has changed",
    "unknown host",
    "revoked host key",
    "strict_host_key_checking",
    // Non-transient configuration / capability errors
    "missing remote_host",
    "missing remote_port",
    "empty bind_host",
    "does not support",
    "unsupported option",
    "no such file or directory",
    "empty argv",
];

/// Return `true` when `err` represents a permanent failure (`EADDRINUSE`, auth
/// failure, host-key mismatch, invalid tunnel spec, etc.) that should fail fast
/// instead of retrying with backoff.
pub fn is_permanent_tunnel_error(err: &anyhow::Error) -> bool {
    for cause in err.chain() {
        if let Some(io_err) = cause.downcast_ref::<std::io::Error>() {
            match io_err.kind() {
                ErrorKind::AddrInUse
                | ErrorKind::AddrNotAvailable
                | ErrorKind::PermissionDenied
                | ErrorKind::InvalidInput
                | ErrorKind::NotFound => return true,
                _ => {}
            }
        }
    }
    let lowered = format!("{err:#}").to_ascii_lowercase();
    PERMANENT_ERROR_FRAGMENTS
        .iter()
        .any(|frag| lowered.contains(frag))
}

/// Validate a [`Tunnel`] definition before attempting to open a transport handle.
pub fn validate_tunnel(tunnel: &Tunnel) -> Result<()> {
    match tunnel.kind {
        TunnelKind::Local | TunnelKind::Dynamic => {
            if tunnel.bind_host.trim().is_empty() {
                bail!(
                    "empty bind_host for {} tunnel '{}'",
                    tunnel.kind,
                    tunnel.name
                );
            }
        }
        TunnelKind::Remote => {}
    }

    match tunnel.kind {
        TunnelKind::Local | TunnelKind::Remote => {
            let host = tunnel.remote_host.as_deref().map(str::trim).unwrap_or("");
            if host.is_empty() {
                bail!(
                    "missing remote_host for {} tunnel '{}'",
                    tunnel.kind,
                    tunnel.name
                );
            }
            if tunnel.remote_port.is_none() {
                bail!(
                    "missing remote_port for {} tunnel '{}'",
                    tunnel.kind,
                    tunnel.name
                );
            }
        }
        TunnelKind::Dynamic => {}
    }
    Ok(())
}

/// Open a single [`ForwardHandle`] for `tunnel` over `transport`.
async fn open_with_transport(
    transport: &dyn SshTransport,
    tunnel: &Tunnel,
    conn: &Connection,
) -> Result<ForwardHandle, TransportError> {
    validate_tunnel(tunnel).map_err(TransportError::permanent)?;
    match tunnel.kind {
        TunnelKind::Local => {
            let remote_host = tunnel.remote_host.as_deref().unwrap_or_default();
            let remote_port = tunnel.remote_port.unwrap_or(0);
            transport
                .forward_local(
                    conn,
                    &tunnel.bind_host,
                    tunnel.bind_port,
                    remote_host,
                    remote_port,
                )
                .await
        }
        TunnelKind::Remote => {
            let local_host = tunnel.remote_host.as_deref().unwrap_or_default();
            let local_port = tunnel.remote_port.unwrap_or(0);
            transport
                .forward_remote(
                    conn,
                    &tunnel.bind_host,
                    tunnel.bind_port,
                    local_host,
                    local_port,
                )
                .await
        }
        TunnelKind::Dynamic => {
            transport
                .forward_dynamic(conn, &tunnel.bind_host, tunnel.bind_port)
                .await
        }
    }
}

async fn open_tunnel_handle(
    source: &TunnelTransport,
    tunnel: &Tunnel,
    conn: &Connection,
) -> Result<ForwardHandle, TransportError> {
    validate_tunnel(tunnel).map_err(TransportError::permanent)?;
    match source {
        TunnelTransport::Auto(cfg) => {
            execute_with_fallback(conn, cfg, |transport| {
                let t = tunnel.clone();
                let c = conn.clone();
                Box::pin(async move { open_with_transport(transport, &t, &c).await })
            })
            .await
        }
        TunnelTransport::Fixed(transport) => {
            open_with_transport(transport.as_ref(), tunnel, conn).await
        }
    }
}

/// Live handle to one supervised tunnel task.
///
/// Dropping a `SupervisedTunnel` signals the supervisor to stop and tear down its
/// [`ForwardHandle`], but callers should await [`Self::stop`] whenever possible so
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
    /// Create a supervisor backed by [`execute_with_fallback`] and the default backoff policy.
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

    /// Stop a single managed tunnel and await clean [`ForwardHandle::cancel`] teardown.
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

async fn wait_for_stop(stop_rx: &mut watch::Receiver<bool>) {
    if *stop_rx.borrow() {
        return;
    }
    loop {
        if stop_rx.changed().await.is_err() {
            return;
        }
        if *stop_rx.borrow() {
            return;
        }
    }
}

fn set_state(tx: &watch::Sender<TunnelRuntimeState>, next: TunnelRuntimeState) {
    let _ = tx.send(next);
}

async fn supervise_loop(
    transport: TunnelTransport,
    config: SupervisorConfig,
    tunnel: Tunnel,
    connection: Connection,
    state_tx: watch::Sender<TunnelRuntimeState>,
    mut stop_rx: watch::Receiver<bool>,
) {
    let mut attempt: u32 = 0;

    loop {
        if *stop_rx.borrow() {
            set_state(&state_tx, TunnelRuntimeState::Stopped);
            return;
        }

        set_state(&state_tx, TunnelRuntimeState::Starting);

        let open_result = tokio::select! {
            biased;
            () = wait_for_stop(&mut stop_rx) => {
                set_state(&state_tx, TunnelRuntimeState::Stopped);
                return;
            }
            res = open_tunnel_handle(&transport, &tunnel, &connection) => res,
        };

        let drop_reason = match open_result {
            Ok(mut handle) => {
                if *stop_rx.borrow() {
                    handle.cancel().await;
                    set_state(&state_tx, TunnelRuntimeState::Stopped);
                    return;
                }

                let since = Utc::now();
                let active_started = tokio::time::Instant::now();
                let mut last_conns = handle.active_conns();
                info!(
                    tunnel = %tunnel.name,
                    kind = %tunnel.kind,
                    host = %connection.host,
                    "tunnel active"
                );
                set_state(
                    &state_tx,
                    TunnelRuntimeState::Active {
                        since,
                        active_conns: last_conns,
                    },
                );

                let poll_interval = config.metrics_poll_interval.max(Duration::from_millis(50));
                let mut metrics_tick = tokio::time::interval(poll_interval);
                metrics_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                metrics_tick.tick().await;

                let reason = loop {
                    tokio::select! {
                        biased;
                        () = wait_for_stop(&mut stop_rx) => {
                            debug!(tunnel = %tunnel.name, "stopping active tunnel");
                            handle.cancel().await;
                            set_state(&state_tx, TunnelRuntimeState::Stopped);
                            return;
                        }
                        exit_res = handle.wait() => {
                            match exit_res {
                                Ok(()) => break "tunnel exited unexpectedly".to_string(),
                                Err(err) => {
                                    let any_err = anyhow::Error::from(err);
                                    let permanent = is_permanent_tunnel_error(&any_err);
                                    let reason = format!("{any_err:#}");
                                    if permanent {
                                        warn!(
                                            tunnel = %tunnel.name,
                                            error = %reason,
                                            "tunnel failed permanently"
                                        );
                                        set_state(
                                            &state_tx,
                                            TunnelRuntimeState::Failed {
                                                reason,
                                                permanent: true,
                                            },
                                        );
                                        return;
                                    }
                                    break reason;
                                }
                            }
                        }
                        _ = metrics_tick.tick() => {
                            let conns = handle.active_conns();
                            if conns != last_conns {
                                last_conns = conns;
                                set_state(
                                    &state_tx,
                                    TunnelRuntimeState::Active {
                                        since,
                                        active_conns: conns,
                                    },
                                );
                            }
                        }
                    }
                };

                if active_started.elapsed() >= config.stable_after {
                    attempt = 0;
                }
                reason
            }
            Err(err) => {
                let any_err = anyhow::Error::from(err);
                let permanent = is_permanent_tunnel_error(&any_err);
                let reason = format!("{any_err:#}");
                if permanent {
                    warn!(
                        tunnel = %tunnel.name,
                        error = %reason,
                        "tunnel open failed permanently"
                    );
                    set_state(
                        &state_tx,
                        TunnelRuntimeState::Failed {
                            reason,
                            permanent: true,
                        },
                    );
                    return;
                }
                reason
            }
        };

        if !tunnel.auto_reconnect {
            warn!(
                tunnel = %tunnel.name,
                error = %drop_reason,
                "tunnel failed (auto_reconnect disabled)"
            );
            set_state(
                &state_tx,
                TunnelRuntimeState::Failed {
                    reason: drop_reason,
                    permanent: false,
                },
            );
            return;
        }

        attempt = attempt.saturating_add(1);
        let delay = config.backoff.delay_for_attempt(attempt);
        let next_retry_ms = u64::try_from(delay.as_millis()).unwrap_or(u64::MAX);
        warn!(
            tunnel = %tunnel.name,
            attempt,
            next_retry_ms,
            error = %drop_reason,
            "tunnel dropped transiently, scheduling reconnect"
        );
        set_state(
            &state_tx,
            TunnelRuntimeState::Reconnecting {
                attempt,
                next_retry_ms,
                last_error: drop_reason,
            },
        );

        tokio::select! {
            biased;
            () = wait_for_stop(&mut stop_rx) => {
                set_state(&state_tx, TunnelRuntimeState::Stopped);
                return;
            }
            () = tokio::time::sleep(delay) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use async_trait::async_trait;
    use tokio::sync::oneshot;

    use crate::services::transport::{ExecOutput, PtyIo, SftpSession, ShellHandle};

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum RecordedCall {
        Local {
            bind_host: String,
            bind_port: u16,
            remote_host: String,
            remote_port: u16,
        },
        Remote {
            remote_bind_host: String,
            remote_bind_port: u16,
            local_host: String,
            local_port: u16,
        },
        Dynamic {
            bind_host: String,
            bind_port: u16,
        },
    }

    enum PlannedOpen {
        /// Stay active until cancelled; record cancellation via `cancelled_count`.
        StayActive,
        /// Return an active handle that drops after `drop_err` is delivered once polled.
        DropWith(String),
        /// Fail immediately during open.
        FailOpen(String),
        /// Fail immediately with a raw `std::io::ErrorKind`.
        FailOpenIo(ErrorKind, String),
    }

    struct FakeTunnelTransport {
        calls: Mutex<Vec<RecordedCall>>,
        plan: Mutex<VecDeque<PlannedOpen>>,
        cancel_count: Arc<AtomicUsize>,
    }

    impl FakeTunnelTransport {
        fn new(plan: impl IntoIterator<Item = PlannedOpen>) -> Arc<Self> {
            Arc::new(Self {
                calls: Mutex::new(Vec::new()),
                plan: Mutex::new(plan.into_iter().collect()),
                cancel_count: Arc::new(AtomicUsize::new(0)),
            })
        }

        fn calls(&self) -> Vec<RecordedCall> {
            self.calls.lock().unwrap().clone()
        }

        fn cancel_count(&self) -> usize {
            self.cancel_count.load(Ordering::SeqCst)
        }

        fn next_handle(&self) -> Result<ForwardHandle, TransportError> {
            let step = self
                .plan
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(PlannedOpen::StayActive);
            match step {
                PlannedOpen::StayActive => {
                    let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
                    let (exit_tx, exit_rx) = oneshot::channel::<Result<(), TransportError>>();
                    let cancels = Arc::clone(&self.cancel_count);
                    let task = tokio::spawn(async move {
                        let _ = cancel_rx.await;
                        cancels.fetch_add(1, Ordering::SeqCst);
                        let _ = exit_tx.send(Ok(()));
                    });
                    Ok(ForwardHandle::with_exit(task, cancel_tx, exit_rx))
                }
                PlannedOpen::DropWith(msg) => {
                    let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
                    let (exit_tx, exit_rx) = oneshot::channel::<Result<(), TransportError>>();
                    let cancels = Arc::clone(&self.cancel_count);
                    let task = tokio::spawn(async move {
                        tokio::select! {
                            biased;
                            _ = cancel_rx => {
                                cancels.fetch_add(1, Ordering::SeqCst);
                                let _ = exit_tx.send(Ok(()));
                            }
                            () = tokio::task::yield_now() => {
                                let _ = exit_tx.send(Err(TransportError::permanent(anyhow::anyhow!(msg))));
                            }
                        }
                    });
                    Ok(ForwardHandle::with_exit(task, cancel_tx, exit_rx))
                }
                PlannedOpen::FailOpen(msg) => Err(TransportError::permanent(anyhow::anyhow!(msg))),
                PlannedOpen::FailOpenIo(kind, msg) => {
                    let io_err = std::io::Error::new(kind, msg);
                    Err(TransportError::permanent(anyhow::Error::from(io_err)))
                }
            }
        }
    }

    #[async_trait]
    impl SshTransport for FakeTunnelTransport {
        async fn open_shell(
            &self,
            _: &Connection,
            _: PtyIo,
        ) -> Result<ShellHandle, TransportError> {
            Err(TransportError::permanent(anyhow::anyhow!("unused")))
        }

        async fn exec(&self, _: &Connection, _: &str) -> Result<ExecOutput, TransportError> {
            Err(TransportError::permanent(anyhow::anyhow!("unused")))
        }

        async fn open_sftp(&self, _: &Connection) -> Result<Box<dyn SftpSession>, TransportError> {
            Err(TransportError::permanent(anyhow::anyhow!("unused")))
        }

        async fn forward_local(
            &self,
            _: &Connection,
            bind_host: &str,
            bind_port: u16,
            remote_host: &str,
            remote_port: u16,
        ) -> Result<ForwardHandle, TransportError> {
            self.calls.lock().unwrap().push(RecordedCall::Local {
                bind_host: bind_host.to_string(),
                bind_port,
                remote_host: remote_host.to_string(),
                remote_port,
            });
            self.next_handle()
        }

        async fn forward_remote(
            &self,
            _: &Connection,
            remote_bind_host: &str,
            remote_bind_port: u16,
            local_host: &str,
            local_port: u16,
        ) -> Result<ForwardHandle, TransportError> {
            self.calls.lock().unwrap().push(RecordedCall::Remote {
                remote_bind_host: remote_bind_host.to_string(),
                remote_bind_port,
                local_host: local_host.to_string(),
                local_port,
            });
            self.next_handle()
        }

        async fn forward_dynamic(
            &self,
            _: &Connection,
            bind_host: &str,
            bind_port: u16,
        ) -> Result<ForwardHandle, TransportError> {
            self.calls.lock().unwrap().push(RecordedCall::Dynamic {
                bind_host: bind_host.to_string(),
                bind_port,
            });
            self.next_handle()
        }

        async fn run_interactive(
            &self,
            _: &Connection,
            _: Option<crate::services::recording::SharedRecorder>,
        ) -> Result<i32, TransportError> {
            Err(TransportError::permanent(anyhow::anyhow!("unused")))
        }

        fn name(&self) -> &'static str {
            "fake-tunnel"
        }
    }

    fn test_conn() -> Connection {
        Connection::new("prod".into(), "prod.example".into(), "ops".into(), 22)
    }

    fn make_tunnel(kind: TunnelKind, auto_reconnect: bool) -> Tunnel {
        let (remote_host, remote_port) = match kind {
            TunnelKind::Local => (Some("db.internal".to_string()), Some(5432)),
            TunnelKind::Remote => (Some("127.0.0.1".to_string()), Some(3000)),
            TunnelKind::Dynamic => (None, None),
        };
        Tunnel::new(
            format!("t-{kind}"),
            Uuid::new_v4(),
            kind,
            "127.0.0.1".to_string(),
            8080,
            remote_host,
            remote_port,
            auto_reconnect,
            None,
        )
    }

    async fn wait_until<F>(rx: &mut watch::Receiver<TunnelRuntimeState>, mut pred: F)
    where
        F: FnMut(&TunnelRuntimeState) -> bool,
    {
        loop {
            if pred(&rx.borrow()) {
                return;
            }
            rx.changed()
                .await
                .expect("state channel closed before predicate matched");
        }
    }

    #[test]
    fn backoff_policy_doubles_and_caps_at_30s() {
        let policy = BackoffPolicy::default();
        assert_eq!(policy.delay_for_attempt(1), Duration::from_secs(1));
        assert_eq!(policy.delay_for_attempt(2), Duration::from_secs(2));
        assert_eq!(policy.delay_for_attempt(3), Duration::from_secs(4));
        assert_eq!(policy.delay_for_attempt(4), Duration::from_secs(8));
        assert_eq!(policy.delay_for_attempt(5), Duration::from_secs(16));
        assert_eq!(policy.delay_for_attempt(6), Duration::from_secs(30));
        assert_eq!(policy.delay_for_attempt(50), Duration::from_secs(30));
    }

    #[test]
    fn error_classification_distinguishes_permanent_and_transient() {
        let eaddrinuse = anyhow::Error::from(std::io::Error::new(
            ErrorKind::AddrInUse,
            "address already in use",
        ));
        assert!(is_permanent_tunnel_error(&eaddrinuse));
        assert!(is_permanent_tunnel_error(&anyhow::anyhow!(
            "bind 127.0.0.1:8080: Address already in use (os error 98)"
        )));
        assert!(is_permanent_tunnel_error(&anyhow::anyhow!(
            "Authentication failed"
        )));
        assert!(is_permanent_tunnel_error(&anyhow::anyhow!(
            "HOST KEY CHANGED for prod.example:22"
        )));
        assert!(is_permanent_tunnel_error(&anyhow::anyhow!(
            "ssh tunnel exited with status 255: Error: remote port forwarding failed for listen port 8080"
        )));

        let reset = anyhow::Error::from(std::io::Error::new(
            ErrorKind::ConnectionReset,
            "connection reset by peer",
        ));
        assert!(!is_permanent_tunnel_error(&reset));
        assert!(!is_permanent_tunnel_error(&anyhow::anyhow!(
            "TCP/SSH connect failed: Connection timed out"
        )));
        assert!(!is_permanent_tunnel_error(&anyhow::anyhow!(
            "remote forward disconnected: connection lost: broken pipe"
        )));
    }

    #[tokio::test]
    async fn dispatches_local_remote_and_dynamic_and_cancels_cleanly() {
        let fake = FakeTunnelTransport::new([
            PlannedOpen::StayActive,
            PlannedOpen::StayActive,
            PlannedOpen::StayActive,
        ]);
        let mut sup = TunnelSupervisor::with_transport(Arc::clone(&fake) as Arc<dyn SshTransport>);
        let conn = test_conn();

        let local = make_tunnel(TunnelKind::Local, false);
        let remote = make_tunnel(TunnelKind::Remote, false);
        let dynamic = make_tunnel(TunnelKind::Dynamic, false);

        let mut rx_l = sup.start(local.clone(), conn.clone()).unwrap();
        let mut rx_r = sup.start(remote.clone(), conn.clone()).unwrap();
        let mut rx_d = sup.start(dynamic.clone(), conn).unwrap();

        wait_until(&mut rx_l, |s| {
            matches!(s, TunnelRuntimeState::Active { .. })
        })
        .await;
        wait_until(&mut rx_r, |s| {
            matches!(s, TunnelRuntimeState::Active { .. })
        })
        .await;
        wait_until(&mut rx_d, |s| {
            matches!(s, TunnelRuntimeState::Active { .. })
        })
        .await;

        assert_eq!(sup.running_count(), 3);
        let calls = fake.calls();
        assert_eq!(calls.len(), 3);
        assert!(calls.contains(&RecordedCall::Local {
            bind_host: "127.0.0.1".into(),
            bind_port: 8080,
            remote_host: "db.internal".into(),
            remote_port: 5432,
        }));
        assert!(calls.contains(&RecordedCall::Remote {
            remote_bind_host: "127.0.0.1".into(),
            remote_bind_port: 8080,
            local_host: "127.0.0.1".into(),
            local_port: 3000,
        }));
        assert!(calls.contains(&RecordedCall::Dynamic {
            bind_host: "127.0.0.1".into(),
            bind_port: 8080,
        }));

        sup.stop_all().await;
        assert_eq!(sup.running_count(), 0);
        assert_eq!(fake.cancel_count(), 3);
        assert_eq!(*rx_l.borrow(), TunnelRuntimeState::Stopped);
        assert_eq!(*rx_r.borrow(), TunnelRuntimeState::Stopped);
        assert_eq!(*rx_d.borrow(), TunnelRuntimeState::Stopped);
    }

    #[tokio::test]
    async fn permanent_errors_fail_fast_without_retry() {
        let cases = [
            PlannedOpen::FailOpenIo(ErrorKind::AddrInUse, "EADDRINUSE".into()),
            PlannedOpen::FailOpen("Authentication failed".into()),
            PlannedOpen::FailOpen("REMOTE HOST IDENTIFICATION HAS CHANGED".into()),
        ];

        for planned in cases {
            let fake = FakeTunnelTransport::new([planned]);
            let sup = TunnelSupervisor::with_transport(Arc::clone(&fake) as Arc<dyn SshTransport>);
            let tunnel = make_tunnel(TunnelKind::Local, true);
            let supervised = sup.spawn(tunnel, test_conn());
            let rx = supervised.subscribe();

            supervised.wait().await;

            assert_eq!(fake.calls().len(), 1, "permanent error must not retry");
            match rx.borrow().clone() {
                TunnelRuntimeState::Failed { permanent, .. } => assert!(permanent),
                other => panic!("expected Failed(permanent=true), got {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn permanent_error_after_active_drop_fails_fast() {
        let fake = FakeTunnelTransport::new([PlannedOpen::DropWith(
            "ssh tunnel exited with status 255: Error: remote port forwarding failed for listen port 8080"
                .into(),
        )]);
        let sup = TunnelSupervisor::with_transport(Arc::clone(&fake) as Arc<dyn SshTransport>);
        let tunnel = make_tunnel(TunnelKind::Remote, true);
        let supervised = sup.spawn(tunnel, test_conn());
        let rx = supervised.subscribe();

        supervised.wait().await;

        assert_eq!(fake.calls().len(), 1);
        match rx.borrow().clone() {
            TunnelRuntimeState::Failed { permanent, reason } => {
                assert!(permanent);
                assert!(reason.contains("remote port forwarding failed"));
            }
            other => panic!("expected Failed(permanent=true), got {other:?}"),
        }
    }

    #[tokio::test]
    async fn transient_errors_backoff_exponentially_with_cap_and_recover() {
        // 5 transient failures (attempts 1..=5 => 40ms, 80ms, 120ms, 120ms, 120ms), then active.
        let fake = FakeTunnelTransport::new([
            PlannedOpen::FailOpen("TCP/SSH connect failed: Connection reset by peer".into()),
            PlannedOpen::FailOpen("TCP/SSH connect failed: Connection timed out".into()),
            PlannedOpen::FailOpen("TCP/SSH connect failed: Connection refused".into()),
            PlannedOpen::FailOpen("TCP/SSH connect failed: broken pipe".into()),
            PlannedOpen::DropWith("remote forward disconnected: connection lost".into()),
            PlannedOpen::StayActive,
        ]);

        let sup = TunnelSupervisor::with_transport(Arc::clone(&fake) as Arc<dyn SshTransport>)
            .with_config(SupervisorConfig {
                backoff: BackoffPolicy {
                    initial: Duration::from_millis(40),
                    max: Duration::from_millis(120),
                },
                stable_after: Duration::from_secs(60),
                metrics_poll_interval: Duration::from_secs(5),
            });
        let tunnel = make_tunnel(TunnelKind::Local, true);
        let supervised = sup.spawn(tunnel, test_conn());
        let mut rx = supervised.subscribe();

        let expected_delays_ms = [40u64, 80, 120, 120, 120];
        let mut observed = Vec::new();

        loop {
            let state = rx.borrow().clone();
            match state {
                TunnelRuntimeState::Reconnecting {
                    attempt,
                    next_retry_ms,
                    ..
                } => {
                    if observed.last().is_none_or(|(a, _)| *a != attempt) {
                        observed.push((attempt, next_retry_ms));
                    }
                }
                TunnelRuntimeState::Active { .. } if fake.calls().len() == 6 => {
                    break;
                }
                TunnelRuntimeState::Failed { reason, .. } => {
                    panic!("unexpected terminal failure during transient backoff: {reason}");
                }
                _ => {}
            }
            rx.changed().await.expect("state channel closed");
        }

        let expected: Vec<(u32, u64)> = expected_delays_ms
            .iter()
            .enumerate()
            .map(|(i, ms)| ((i + 1) as u32, *ms))
            .collect();
        assert_eq!(observed, expected);
        assert_eq!(fake.calls().len(), 6);

        supervised.stop().await;
        assert_eq!(fake.cancel_count(), 1);
        assert_eq!(*rx.borrow(), TunnelRuntimeState::Stopped);
    }

    #[tokio::test]
    async fn transient_error_without_auto_reconnect_fails_non_permanently() {
        let fake = FakeTunnelTransport::new([PlannedOpen::FailOpen(
            "TCP/SSH connect failed: Connection reset by peer".into(),
        )]);
        let sup = TunnelSupervisor::with_transport(Arc::clone(&fake) as Arc<dyn SshTransport>);
        let tunnel = make_tunnel(TunnelKind::Local, false);
        let supervised = sup.spawn(tunnel, test_conn());
        let rx = supervised.subscribe();

        supervised.wait().await;

        assert_eq!(fake.calls().len(), 1);
        match rx.borrow().clone() {
            TunnelRuntimeState::Failed { permanent, .. } => assert!(!permanent),
            other => panic!("expected Failed(permanent=false), got {other:?}"),
        }
    }

    #[tokio::test]
    async fn cancellation_during_backoff_stops_immediately_without_retrying() {
        let fake = FakeTunnelTransport::new([
            PlannedOpen::FailOpen("TCP/SSH connect failed: Connection timed out".into()),
            PlannedOpen::StayActive,
        ]);
        // Default 1s initial backoff gives ample time to cancel before attempt 2.
        let sup = TunnelSupervisor::with_transport(Arc::clone(&fake) as Arc<dyn SshTransport>);
        let tunnel = make_tunnel(TunnelKind::Dynamic, true);
        let supervised = sup.spawn(tunnel, test_conn());
        let mut rx = supervised.subscribe();

        wait_until(&mut rx, |s| {
            matches!(
                s,
                TunnelRuntimeState::Reconnecting {
                    attempt: 1,
                    next_retry_ms: 1_000,
                    ..
                }
            )
        })
        .await;

        supervised.stop().await;

        assert_eq!(fake.calls().len(), 1);
        assert_eq!(*rx.borrow(), TunnelRuntimeState::Stopped);
    }
}
