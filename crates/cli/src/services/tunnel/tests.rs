use std::collections::VecDeque;
use std::io::ErrorKind;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use tokio::sync::{oneshot, watch};
use uuid::Uuid;

use super::{BackoffPolicy, SupervisorConfig, TunnelSupervisor, is_permanent_tunnel_error};
use crate::models::{Connection, Tunnel, TunnelKind, TunnelRuntimeState};
use crate::services::transport::{
    ExecOutput, ForwardHandle, PtyIo, SftpSession, ShellHandle, SshTransport, TransportError,
};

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
    async fn open_shell(&self, _: &Connection, _: PtyIo) -> Result<ShellHandle, TransportError> {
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
