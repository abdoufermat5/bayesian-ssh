//! Run lifecycle: events, start/end, stop, circuit-breaker pause and resume.

use super::error::{ResumeError, ToolError};
use super::run_context::RunContext;
use crate::services::ai::mcp::tunnels::{ActiveTunnel, MAX_ACTIVE_TUNNELS};
use crate::services::ai::mcp::util::sha256_hex;
use crate::services::ai::types::AiEvent;
use anyhow::Result;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;
use tokio::sync::broadcast;
use tracing::warn;

impl RunContext {
    pub fn subscribe(&self) -> broadcast::Receiver<AiEvent> {
        self.events.subscribe()
    }

    pub fn events(&self) -> broadcast::Sender<AiEvent> {
        self.events.clone()
    }

    /// True when a desktop or watcher has sent `Subscribe` on the control socket
    /// (or a test holds a live `subscribe()` receiver). A Hello-only control
    /// connection such as `bssh ai approve` does not count.
    pub fn has_event_subscribers(&self) -> bool {
        self.events.receiver_count() > 0
    }

    pub fn client(&self) -> String {
        self.client.lock().map(|c| c.clone()).unwrap_or_default()
    }

    /// Record the self-reported client and emit `RunStarted` (once).
    pub fn start(&self, client: &str) {
        if let Ok(mut c) = self.client.lock() {
            *c = client.to_string();
        }
        if let Some(b) = self.local_broker.get() {
            b.set_client(client);
        }
        if self.start_emitted.swap(true, Ordering::SeqCst) {
            return;
        }
        let policy_json = serde_json::to_string(&self.policy).unwrap_or_default();
        let ev = AiEvent::RunStarted {
            run_id: self.run_id.clone(),
            client: client.to_string(),
            on_behalf_of: whoami::username(),
            policy: self.policy_name.clone(),
            policy_hash: sha256_hex(policy_json.as_bytes()),
        };
        if let Err(e) = self.emit(&ev) {
            warn!("audit RunStarted: {e:#}");
        }
    }

    /// Emit `RunEnded` once.
    pub fn end(&self, reason: &str) {
        if self.end_emitted.swap(true, Ordering::SeqCst) {
            return;
        }
        let ev = AiEvent::RunEnded {
            run_id: self.run_id.clone(),
            reason: reason.to_string(),
        };
        if let Err(e) = self.emit(&ev) {
            warn!("audit RunEnded: {e:#}");
        }
    }

    /// Kill switch: no more calls succeed, active tunnels are torn down, the transport shuts down.
    pub fn stop(&self, reason: &str) {
        self.stopped.store(true, Ordering::SeqCst);
        self.stop_tx.send_replace(true);
        self.close_all_tunnels();
        self.end(reason);
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    /// Resolves when the run is stopped (kill switch, breaker, TTL).
    pub async fn stopped(&self) {
        let mut rx = self.stop_tx.subscribe();
        while !*rx.borrow() {
            if rx.changed().await.is_err() {
                return;
            }
        }
    }

    pub fn emit(&self, ev: &AiEvent) -> Result<()> {
        let res = self.deps.audit.record(ev);
        // No subscribers is normal.
        let _ = self.events.send(ev.clone());
        res
    }

    /// Run still allowed to make calls?
    pub fn check_alive(&self) -> Result<(), ToolError> {
        if self.is_stopped() {
            return Err(ToolError::Denied(
                "this run was stopped; ask the user to start a new agent session".into(),
            ));
        }
        if self.is_paused() {
            let reason = self
                .pause_reason
                .lock()
                .ok()
                .and_then(|r| r.clone())
                .unwrap_or_else(|| "too many denials in a minute".into());
            return Err(ToolError::Denied(format!(
                "{reason}; the user can resume it with `bssh ai resume {}` or in the desktop app",
                self.short_run_id()
            )));
        }
        if Instant::now() >= self.deadline {
            self.stop("run TTL reached");
            return Err(ToolError::Denied(
                "this run has expired (TTL) and stopped; ask the user to restart the agent".into(),
            ));
        }
        Ok(())
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    /// First 8 characters of the run id, as `bssh ai status` shows it.
    pub fn short_run_id(&self) -> &str {
        self.run_id.get(..8).unwrap_or(&self.run_id)
    }

    /// Pause the run after the circuit breaker tripped. Calls are refused (except `status`
    /// and `wait_approval`) until [`resume`](Self::resume); active tunnels are forcibly torn
    /// down immediately, while the run itself is not permanently stopped.
    pub(super) fn pause(&self, reason: String) {
        if self.paused.swap(true, Ordering::SeqCst) {
            return;
        }
        self.close_all_tunnels();
        if let Ok(mut r) = self.pause_reason.lock() {
            *r = Some(reason.clone());
        }
        let ev = AiEvent::Paused {
            run_id: self.run_id.clone(),
            reason,
        };
        if let Err(e) = self.emit(&ev) {
            warn!("audit Paused: {e:#}");
        }
    }

    /// Number of currently active ephemeral tunnels in this run.
    pub fn active_tunnel_count(&self) -> usize {
        self.tunnels.lock().map(|m| m.len()).unwrap_or(0)
    }

    /// Register an opened ephemeral tunnel, enforcing the hard 4-tunnel cap and starting
    /// the run-TTL deadline reaper if not already running. Returns the new active count.
    pub fn register_tunnel(self: &Arc<Self>, mut tunnel: ActiveTunnel) -> Result<usize, ToolError> {
        if self.is_stopped() || self.is_paused() || Instant::now() >= self.deadline {
            tunnel.close();
            return Err(ToolError::Denied(
                "cannot register tunnel: the run is no longer active".into(),
            ));
        }
        let count = {
            let mut map = self
                .tunnels
                .lock()
                .map_err(|_| ToolError::Failed("internal tunnel lock poisoned".into()))?;
            if map.len() >= MAX_ACTIVE_TUNNELS {
                tunnel.close();
                return Err(ToolError::Denied(format!(
                    "tunnel limit reached: at most {MAX_ACTIVE_TUNNELS} active tunnels per run"
                )));
            }
            map.insert(tunnel.tunnel_id.clone(), tunnel);
            map.len()
        };
        self.ensure_tunnel_reaper();
        Ok(count)
    }

    /// Close a single active tunnel by id. Returns the remaining active tunnel count.
    pub fn close_tunnel(&self, tunnel_id: &str) -> Result<usize, ToolError> {
        let mut map = self
            .tunnels
            .lock()
            .map_err(|_| ToolError::Failed("internal tunnel lock poisoned".into()))?;
        let Some(mut handle) = map.remove(tunnel_id) else {
            return Err(ToolError::Invalid(format!(
                "unknown or already closed tunnel '{tunnel_id}'"
            )));
        };
        handle.close();
        Ok(map.len())
    }

    /// Forcibly close and remove every active tunnel belonging to this run.
    pub fn close_all_tunnels(&self) -> usize {
        let drained: Vec<ActiveTunnel> = match self.tunnels.lock() {
            Ok(mut map) => map.drain().map(|(_, t)| t).collect(),
            Err(poisoned) => poisoned.into_inner().drain().map(|(_, t)| t).collect(),
        };
        let n = drained.len();
        for mut t in drained {
            t.close();
        }
        n
    }

    /// Spawn a background timer that closes all active tunnels if the run TTL expires even
    /// while the agent is idle.
    fn ensure_tunnel_reaper(self: &Arc<Self>) {
        if self.tunnel_reaper_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let weak = Arc::downgrade(self);
        let deadline = tokio::time::Instant::from_std(self.deadline);
        let mut stop_rx = self.stop_tx.subscribe();
        tokio::spawn(async move {
            tokio::select! {
                _ = tokio::time::sleep_until(deadline) => {
                    if let Some(ctx) = weak.upgrade() {
                        ctx.stop("run TTL reached");
                    }
                }
                _ = stop_rx.changed() => {}
            }
        });
    }

    /// Clear a circuit-breaker pause and the denial window. Stop is final, so a stopped run
    /// cannot be resumed.
    ///
    /// # Errors
    ///
    /// [`ResumeError::Stopped`] when the run was stopped, [`ResumeError::NotPaused`] when no
    /// pause is in effect.
    pub fn resume(&self, by: &str) -> Result<(), ResumeError> {
        if self.is_stopped() {
            return Err(ResumeError::Stopped);
        }
        if !self.paused.swap(false, Ordering::SeqCst) {
            return Err(ResumeError::NotPaused);
        }
        if let Ok(mut r) = self.pause_reason.lock() {
            *r = None;
        }
        // A resume starts a fresh window: the denials that tripped it don't count again.
        if let Ok(mut d) = self.denials.lock() {
            d.clear();
        }
        let ev = AiEvent::Resumed {
            run_id: self.run_id.clone(),
            by: by.to_string(),
        };
        if let Err(e) = self.emit(&ev) {
            warn!("audit Resumed: {e:#}");
        }
        Ok(())
    }
}

impl Drop for RunContext {
    fn drop(&mut self) {
        self.close_all_tunnels();
    }
}
