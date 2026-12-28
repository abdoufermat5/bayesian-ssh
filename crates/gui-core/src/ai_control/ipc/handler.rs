#[cfg(unix)]
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
use bayesian_ssh::services::ai::control_client::{self, ControlClient};
#[cfg(unix)]
use bayesian_ssh::services::ai::ipc::{HandoffPayload, ServerMsg};
#[cfg(unix)]
use bayesian_ssh::services::ai::types::{AiEvent, ToolName};
#[cfg(unix)]
use chrono::Utc;

#[cfg(unix)]
use super::sync_run_counts;
use crate::ai_control::LiveAiSnapshot;
#[cfg(unix)]
use crate::ai_control::format::{approval_request_to_item, summarize_ai_event};
#[cfg(unix)]
use crate::ai_control::{LiveActivityItem, LiveAiRun, LiveGrantItem, LiveHandoffItem};
use crate::events::EventBus;
#[cfg(unix)]
use crate::events::{CoreEvent, ToastLevel};

#[cfg(unix)]
const MAX_LIVE_ACTIVITY: usize = 50;
#[cfg(unix)]
const MAX_LIVE_HANDOFFS: usize = 12;

/// Long-lived supervisor task: discovers `<ai_dir>/runs/*.sock` and maintains one persistent
/// subscribed connection (`ClientMsg::Subscribe`) per live run for instant push delivery.
pub(in crate::ai_control) async fn run_control_supervisor(
    watched_ai_dir: Arc<Mutex<PathBuf>>,
    live: Arc<Mutex<LiveAiSnapshot>>,
    stop_flag: Arc<AtomicBool>,
    bus: EventBus,
) {
    #[cfg(unix)]
    {
        let mut active_dir = watched_ai_dir
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|p| p.into_inner().clone());
        let mut tasks: HashMap<PathBuf, tokio::task::JoinHandle<()>> = HashMap::new();

        while !stop_flag.load(Ordering::Relaxed) {
            let desired_dir = watched_ai_dir
                .lock()
                .map(|g| g.clone())
                .unwrap_or_else(|p| p.into_inner().clone());
            if desired_dir != active_dir {
                for (_, handle) in tasks.drain() {
                    handle.abort();
                }
                active_dir = desired_dir;
                if let Ok(mut guard) = live.lock() {
                    *guard = LiveAiSnapshot::default();
                }
                bus.emit(CoreEvent::AiControlUpdated);
            }

            // Reap finished subscriber tasks.
            tasks.retain(|_, handle| !handle.is_finished());

            // Fast-path: zero connects when no `.sock` files exist.
            for sock in control_client::list_sockets(&active_dir) {
                if tasks.contains_key(&sock) {
                    continue;
                }
                let task_sock = sock.clone();
                let task_live = Arc::clone(&live);
                let task_bus = bus.clone();
                let handle = tokio::spawn(async move {
                    subscribe_single_run(task_sock, task_live, task_bus).await;
                });
                tasks.insert(sock, handle);
            }

            tokio::time::sleep(Duration::from_secs(2)).await;
        }

        for (_, handle) in tasks.drain() {
            handle.abort();
        }
    }

    #[cfg(not(unix))]
    {
        let _ = (watched_ai_dir, live, stop_flag, bus);
        let _ = Ordering::Relaxed;
    }
}

#[cfg(unix)]
async fn subscribe_single_run(
    socket_path: PathBuf,
    live: Arc<Mutex<LiveAiSnapshot>>,
    bus: EventBus,
) {
    let mut client = match ControlClient::connect(&socket_path, "bssh-gpui").await {
        Ok(c) => c,
        Err(err) => {
            let stale = err
                .chain()
                .filter_map(|c| c.downcast_ref::<std::io::Error>())
                .any(|io| {
                    matches!(
                        io.kind(),
                        std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
                    )
                });
            if stale {
                let _ = std::fs::remove_file(&socket_path);
            }
            return;
        }
    };

    let initial_pending = client.pending().await.unwrap_or_default();
    let initial_grants = client.grants().await.unwrap_or_default();
    if client.subscribe().await.is_err() {
        return;
    }

    let hello = client.hello.clone();
    {
        let mut guard = live.lock().unwrap_or_else(|p| p.into_inner());
        guard.runs.retain(|r| r.socket_path != socket_path);
        guard.runs.push(LiveAiRun {
            run_id: hello.run_id.clone(),
            client: hello.client.clone(),
            policy: hello.policy.clone(),
            started_at: hello.started_at.clone(),
            hosts: hello.hosts.clone(),
            pending_count: initial_pending.len(),
            grant_count: initial_grants.len(),
            paused_reason: None,
            socket_path: socket_path.clone(),
        });

        guard.approvals.retain(|a| a.socket_path != socket_path);
        for req in initial_pending {
            guard
                .approvals
                .push(approval_request_to_item(req, socket_path.clone()));
        }

        guard.grants.retain(|g| g.socket_path != socket_path);
        for g in initial_grants {
            guard.grants.push(LiveGrantItem {
                grant_id: g.grant_id,
                run_id: hello.run_id.clone(),
                socket_path: socket_path.clone(),
                tool: format!("{:?}", g.tool),
                host: g.hosts,
                expires_at: g.expires_at,
            });
        }
        sync_run_counts(&mut guard);
    }
    bus.emit(CoreEvent::AiControlUpdated);

    loop {
        match client.recv().await {
            Ok(ServerMsg::NewRequest { request }) => {
                let item = approval_request_to_item(request, socket_path.clone());
                let toast_msg =
                    format!("MCP approval requested on {} ({})", item.host, item.client);
                {
                    let mut guard = live.lock().unwrap_or_else(|p| p.into_inner());
                    if !guard
                        .approvals
                        .iter()
                        .any(|a| a.request_id == item.request_id)
                    {
                        guard.approvals.push(item);
                    }
                    sync_run_counts(&mut guard);
                }
                bus.emit(CoreEvent::Toast {
                    level: ToastLevel::Warning,
                    message: toast_msg,
                });
                bus.emit(CoreEvent::AiControlUpdated);
            }
            Ok(ServerMsg::Event { event }) => {
                let mut toast: Option<(ToastLevel, String)> = None;
                {
                    let mut guard = live.lock().unwrap_or_else(|p| p.into_inner());

                    // Update live state for approvals, breaker pause/resume, and handoff_session.
                    match &event {
                        AiEvent::Approval { request_id, .. } => {
                            guard.approvals.retain(|a| a.request_id != *request_id);
                        }
                        AiEvent::Paused { reason, .. } => {
                            for r in &mut guard.runs {
                                if r.socket_path == socket_path {
                                    r.paused_reason = Some(reason.clone());
                                }
                            }
                            toast = Some((
                                ToastLevel::Error,
                                format!("AI circuit breaker paused {}: {reason}", hello.client),
                            ));
                        }
                        AiEvent::Resumed { by, .. } => {
                            for r in &mut guard.runs {
                                if r.socket_path == socket_path {
                                    r.paused_reason = None;
                                }
                            }
                            toast = Some((
                                ToastLevel::Success,
                                format!("AI run {} resumed by {by}", hello.client),
                            ));
                        }
                        AiEvent::Call { call, .. } if call.tool == ToolName::HandoffSession => {
                            if let Ok(payload) =
                                serde_json::from_value::<HandoffPayload>(call.args.clone())
                            {
                                let item = LiveHandoffItem {
                                    handoff_id: payload.handoff_id.clone(),
                                    run_id: payload.run_id,
                                    client: hello.client.clone(),
                                    host: payload.host.clone(),
                                    summary: payload.summary.clone(),
                                    cwd: payload.cwd,
                                    suggested_command: payload.suggested_command,
                                    created_at: payload.created_at,
                                };
                                guard.handoffs.retain(|h| h.handoff_id != item.handoff_id);
                                guard.handoffs.insert(0, item);
                                guard.handoffs.truncate(MAX_LIVE_HANDOFFS);
                                toast = Some((
                                    ToastLevel::Info,
                                    format!(
                                        "AI Handoff on {} ({}): {}",
                                        payload.host, hello.client, payload.summary
                                    ),
                                ));
                            }
                        }
                        _ => {}
                    }

                    let (kind, summary, sev) = summarize_ai_event(&event);
                    guard.activity.insert(
                        0,
                        LiveActivityItem {
                            ts: Utc::now().format("%H:%M:%S").to_string(),
                            run_id: hello.run_id.clone(),
                            client: hello.client.clone(),
                            kind,
                            summary,
                            severity: sev.to_string(),
                        },
                    );
                    guard.activity.truncate(MAX_LIVE_ACTIVITY);
                    sync_run_counts(&mut guard);
                }
                if let Some((level, message)) = toast {
                    bus.emit(CoreEvent::Toast { level, message });
                }
                bus.emit(CoreEvent::AiControlUpdated);
            }
            Ok(ServerMsg::Pending { requests }) => {
                let mut guard = live.lock().unwrap_or_else(|p| p.into_inner());
                guard.approvals.retain(|a| a.socket_path != socket_path);
                for req in requests {
                    guard
                        .approvals
                        .push(approval_request_to_item(req, socket_path.clone()));
                }
                sync_run_counts(&mut guard);
                bus.emit(CoreEvent::AiControlUpdated);
            }
            Ok(ServerMsg::Grants { grants }) => {
                let mut guard = live.lock().unwrap_or_else(|p| p.into_inner());
                guard.grants.retain(|g| g.socket_path != socket_path);
                for g in grants {
                    guard.grants.push(LiveGrantItem {
                        grant_id: g.grant_id,
                        run_id: hello.run_id.clone(),
                        socket_path: socket_path.clone(),
                        tool: format!("{:?}", g.tool),
                        host: g.hosts,
                        expires_at: g.expires_at,
                    });
                }
                sync_run_counts(&mut guard);
                bus.emit(CoreEvent::AiControlUpdated);
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }

    // Run disconnected: remove active run, pending approvals, and grants, while keeping
    // any delivered handoffs and recent activity visible to the operator.
    {
        let mut guard = live.lock().unwrap_or_else(|p| p.into_inner());
        guard.runs.retain(|r| r.socket_path != socket_path);
        guard.approvals.retain(|a| a.socket_path != socket_path);
        guard.grants.retain(|g| g.socket_path != socket_path);
    }
    bus.emit(CoreEvent::AiControlUpdated);
}
