use std::path::PathBuf;

use anyhow::Result;
#[cfg(unix)]
use bayesian_ssh::services::ai::control_client::ControlClient;
use bayesian_ssh::services::ai::types::{ApprovalOutcome, Grant, ToolName};
use chrono::Utc;
use uuid::Uuid;

use super::sync_run_counts;
use crate::ai_control::{
    AiControlPlane, LiveGrantItem, current_operator_name, run_control_io, run_control_io_value,
};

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
