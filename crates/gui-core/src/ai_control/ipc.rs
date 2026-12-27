//! Persistent Unix control-socket supervisor and operator decision commands.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use anyhow::Result;
#[cfg(unix)]
use bayesian_ssh::services::ai::control_client::{self, ControlClient};
#[cfg(unix)]
use bayesian_ssh::services::ai::ipc::{HandoffPayload, ServerMsg};
#[cfg(unix)]
use bayesian_ssh::services::ai::types::AiEvent;
use bayesian_ssh::services::ai::types::{ApprovalOutcome, Grant, ToolName};
use chrono::Utc;
use uuid::Uuid;

use super::format::{approval_request_to_item, summarize_ai_event};
use super::{
    AiControlPlane, LiveActivityItem, LiveAiRun, LiveAiSnapshot, LiveGrantItem, LiveHandoffItem,
    current_operator_name, run_control_io, run_control_io_value,
};
use crate::events::{CoreEvent, EventBus, ToastLevel};

const MAX_LIVE_ACTIVITY: usize = 50;
const MAX_LIVE_HANDOFFS: usize = 12;

impl AiControlPlane {
    /// Sends a real `Approve` or `Deny` decision over the Unix control socket of a live MCP run.
    pub fn decide_live_approval(
        &self,
        socket_path: PathBuf,
        request_id: String,
        approve: bool,
        reason: Option<String>,
    ) -> Result<()> {
        let by = current_operator_name();
        let outcome = if approve {
            ApprovalOutcome::Approved {
                by,
                channel: "bssh-gpui".to_string(),
                grant: None,
            }
        } else {
            ApprovalOutcome::Denied { by, reason }
        };

        let req_id_cache = request_id.clone();
        run_control_io(async move {
            #[cfg(unix)]
            {
                let mut client = ControlClient::connect(&socket_path, "bssh-gpui").await?;
                client.decide(&request_id, outcome).await
            }
            #[cfg(not(unix))]
            {
                let _ = (socket_path, request_id, outcome);
                anyhow::bail!("Unix control sockets are not supported on this platform")
            }
        })?;

        if let Ok(mut live) = self.live.lock() {
            live.approvals.retain(|a| a.request_id != req_id_cache);
            sync_run_counts(&mut live);
        }
        Ok(())
    }

    /// Approves a single-tool request AND issues a time-boxed grant scoped to `(tool, host)`
    /// for `minutes` minutes (capped by the MCP server to its policy maximum).
    pub fn decide_live_approval_with_grant(
        &self,
        socket_path: PathBuf,
        request_id: String,
        tool: ToolName,
        host: String,
        minutes: i64,
    ) -> Result<()> {
        let by = current_operator_name();
        let expires_at =
            (Utc::now() + chrono::Duration::minutes(minutes.clamp(1, 480))).to_rfc3339();
        let grant = Grant {
            grant_id: format!("grant-{}", Uuid::new_v4().simple()),
            run_id: None,
            tool,
            hosts: host,
            target: None,
            expires_at,
        };
        let outcome = ApprovalOutcome::Approved {
            by,
            channel: "bssh-gpui".to_string(),
            grant: Some(grant),
        };

        let req_id_cache = request_id.clone();
        let sock_cache = socket_path.clone();
        let refreshed_grants = run_control_io_value(async move {
            #[cfg(unix)]
            {
                let mut client = ControlClient::connect(&socket_path, "bssh-gpui").await?;
                client.decide(&request_id, outcome).await?;
                let grants = client.grants().await.unwrap_or_default();
                Ok((client.hello.run_id, grants))
            }
            #[cfg(not(unix))]
            {
                let _ = (socket_path, request_id, outcome);
                anyhow::bail!("Unix control sockets are not supported on this platform")
            }
        })?;

        if let Ok(mut live) = self.live.lock() {
            live.approvals.retain(|a| a.request_id != req_id_cache);
            let (run_id, grants) = refreshed_grants;
            live.grants.retain(|g| g.socket_path != sock_cache);
            for g in grants {
                live.grants.push(LiveGrantItem {
                    grant_id: g.grant_id,
                    run_id: run_id.clone(),
                    socket_path: sock_cache.clone(),
                    tool: format!("{:?}", g.tool),
                    host: g.hosts,
                    expires_at: g.expires_at,
                });
            }
            sync_run_counts(&mut live);
        }
        Ok(())
    }

    /// Sends an immediate kill-switch `Stop` command to a live MCP run.
    pub fn stop_live_run(&self, socket_path: PathBuf, reason: &str) -> Result<()> {
        let reason = reason.to_string();
        let sock_cache = socket_path.clone();
        run_control_io(async move {
            #[cfg(unix)]
            {
                let mut client = ControlClient::connect(&socket_path, "bssh-gpui").await?;
                client.stop(&reason).await
            }
            #[cfg(not(unix))]
            {
                let _ = (socket_path, reason);
                anyhow::bail!("Unix control sockets are not supported on this platform")
            }
        })?;

        if let Ok(mut live) = self.live.lock() {
            live.runs.retain(|r| r.socket_path != sock_cache);
            live.approvals.retain(|a| a.socket_path != sock_cache);
            live.grants.retain(|g| g.socket_path != sock_cache);
        }
        Ok(())
    }

    /// Emergency kill-switch: stops every live MCP run in the active workspace.
    pub fn stop_all_runs(&self, reason: &str) -> usize {
        let sockets: Vec<PathBuf> = self
            .snapshot()
            .runs
            .into_iter()
            .map(|r| r.socket_path)
            .collect();
        let mut stopped = 0usize;
        for sock in sockets {
            if self.stop_live_run(sock, reason).is_ok() {
                stopped += 1;
            }
        }
        stopped
    }

    /// Sends `Resume` to clear a circuit-breaker pause on a live MCP run.
    pub fn resume_live_run(&self, socket_path: PathBuf) -> Result<()> {
        let by = current_operator_name();
        let sock_cache = socket_path.clone();
        run_control_io(async move {
            #[cfg(unix)]
            {
                let mut client = ControlClient::connect(&socket_path, "bssh-gpui").await?;
                client.resume(&by).await
            }
            #[cfg(not(unix))]
            {
                let _ = (socket_path, by);
                anyhow::bail!("Unix control sockets are not supported on this platform")
            }
        })?;
        if let Ok(mut live) = self.live.lock() {
            for run in &mut live.runs {
                if run.socket_path == sock_cache {
                    run.paused_reason = None;
                }
            }
        }
        Ok(())
    }

    /// Revokes an active time-boxed grant on a live MCP run.
    pub fn revoke_live_grant(&self, socket_path: PathBuf, grant_id: String) -> Result<()> {
        let grant_id_cache = grant_id.clone();
        run_control_io(async move {
            #[cfg(unix)]
            {
                let mut client = ControlClient::connect(&socket_path, "bssh-gpui").await?;
                client.revoke_grant(&grant_id).await
            }
            #[cfg(not(unix))]
            {
                let _ = (socket_path, grant_id);
                anyhow::bail!("Unix control sockets are not supported on this platform")
            }
        })?;
        if let Ok(mut live) = self.live.lock() {
            live.grants.retain(|g| g.grant_id != grant_id_cache);
            sync_run_counts(&mut live);
        }
        Ok(())
    }
}

/// Long-lived supervisor task: discovers `<ai_dir>/runs/*.sock` and maintains one persistent
/// subscribed connection (`ClientMsg::Subscribe`) per live run for instant push delivery.
pub(super) async fn run_control_supervisor(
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

fn sync_run_counts(snapshot: &mut LiveAiSnapshot) {
    for run in &mut snapshot.runs {
        run.pending_count = snapshot
            .approvals
            .iter()
            .filter(|a| a.socket_path == run.socket_path)
            .count();
        run.grant_count = snapshot
            .grants
            .iter()
            .filter(|g| g.socket_path == run.socket_path)
            .count();
    }
}
