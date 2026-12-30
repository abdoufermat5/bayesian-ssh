//! Teams side of bssh AI: approvals relayed to admins, audit forwarding.
//!
//! - [`RelayBroker`]: an [`ApprovalBroker`] that posts the request, end-to-end
//!   encrypted, to the team's admin devices and waits for their signed
//!   decisions (T2: one admin, T3: two distinct admins).
//! - [`forward_event`]: queues an event from the local audit chain; the next
//!   Teams sync encrypts it to the team audit key, signs it as the new
//!   `ai_*` audit kinds and uploads it. A no-op outside Teams.
//!
//! The server sees the team, the acting device, kind, size and time, never
//! commands, hosts or output (PERIMETER.md).

use super::types::{
    AiEvent, ApprovalBroker, ApprovalOutcome, ApprovalRequest, ApprovalSubject, Tier,
};
use crate::config::AppConfig;
use crate::database::Database;
use crate::services::teams::TeamsStore;
use crate::services::teams::agent::AgentRuntime;
use crate::services::teams::codec::VaultCodec;
use crate::services::teams::relay::{Peer, RelayEndpoint, RelayRequestPayload, Verdict};
use crate::services::teams::session::{kind_from_str, kind_str};
use crate::services::teams::store::AuditAppend;
use anyhow::{Result, anyhow};
use async_trait::async_trait;
use bssh_teams_proto::api::{AuditActor, AuditKind};
use chrono::{DateTime, Utc};
use rusqlite::params;
use std::collections::HashSet;
use std::sync::RwLock;
use std::time::{Duration, Instant};
use uuid::Uuid;

// ---------------------------------------------------------------- broker

/// Approvals through the team's admins' devices.
pub struct RelayBroker {
    endpoint: RelayEndpoint,
    agent_name: String,
    approvers: Vec<Peer>,
    default_timeout: Duration,
}

impl RelayBroker {
    pub fn new(
        endpoint: RelayEndpoint,
        agent_name: String,
        approvers: Vec<Peer>,
        default_timeout: Duration,
    ) -> Self {
        Self {
            endpoint,
            agent_name,
            approvers,
            default_timeout,
        }
    }

    /// The broker of a gateway agent: approvers are the admins pinned in its credential.
    pub fn from_runtime(rt: &AgentRuntime, config: &AppConfig) -> Self {
        Self::new(
            RelayEndpoint {
                team_id: rt.cred.team_id,
                device_id: rt.cred.device_id,
                keys: rt.keys.clone(),
                transport: rt.client.clone(),
            },
            rt.cred.agent_name.clone(),
            rt.cred.approvers.clone(),
            Duration::from_secs(config.ai.approval_timeout_secs),
        )
    }

    fn deadline(&self, req: &ApprovalRequest) -> Duration {
        let until_expiry = DateTime::parse_from_rfc3339(&req.expires_at)
            .ok()
            .and_then(|t| (t.with_timezone(&Utc) - Utc::now()).to_std().ok());
        until_expiry
            .unwrap_or(self.default_timeout)
            .min(self.default_timeout)
    }
}

#[async_trait]
impl ApprovalBroker for RelayBroker {
    async fn request(&self, req: ApprovalRequest) -> Result<ApprovalOutcome> {
        let needed: usize = if req.tier == Tier::TwoPerson { 2 } else { 1 };
        let accounts: HashSet<Uuid> = self.approvers.iter().map(|p| p.account_id).collect();
        if accounts.len() < needed {
            return Ok(ApprovalOutcome::Denied {
                by: "bssh".into(),
                reason: Some(format!(
                    "{needed} distinct admins are needed but only {} are pinned for this agent",
                    accounts.len()
                )),
            });
        }
        let wait = self.deadline(&req);
        if wait.is_zero() {
            return Ok(ApprovalOutcome::Expired);
        }
        let relay_id = Uuid::parse_str(&req.request_id).unwrap_or_else(|_| Uuid::new_v4());
        let payload = RelayRequestPayload {
            v: 1,
            agent: self.agent_name.clone(),
            required_approvals: needed as u8,
            request: req,
        };
        let hash = self
            .endpoint
            .send_request(relay_id, &payload, &self.approvers, wait)
            .await?;
        let verdict = self
            .endpoint
            .wait_verdict(
                relay_id,
                &hash,
                &self.approvers,
                needed,
                Instant::now() + wait,
            )
            .await?;
        Ok(match verdict {
            Verdict::Approved { by, grant } => ApprovalOutcome::Approved {
                by: by.join(" + "),
                channel: "teams-relay".into(),
                grant,
            },
            Verdict::Denied { by, reason } => ApprovalOutcome::Denied { by, reason },
            Verdict::Expired => ApprovalOutcome::Expired,
        })
    }
}

// ---------------------------------------------------------------- forwarding

/// Set by the gateway: events then belong to this agent in its own Teams store.
#[derive(Clone)]
pub struct AgentContext {
    /// Config whose database is the agent's Teams store.
    pub agent_config: AppConfig,
    pub team_id: Uuid,
    pub agent_name: String,
}

static AGENT_CONTEXT: RwLock<Option<AgentContext>> = RwLock::new(None);

pub fn set_agent_context(ctx: Option<AgentContext>) {
    if let Ok(mut g) = AGENT_CONTEXT.write() {
        *g = ctx;
    }
}

pub(super) fn agent_context() -> Option<AgentContext> {
    AGENT_CONTEXT.read().ok().and_then(|g| g.clone())
}

pub(super) const PENDING_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS ai_audit_pending (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    team_id TEXT NOT NULL,
    entry_id TEXT,
    kind TEXT NOT NULL,
    occurred_at TEXT NOT NULL,
    actor_json TEXT NOT NULL,
    detail_json TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS ai_audit_runs (
    run_id TEXT PRIMARY KEY,
    team_id TEXT,
    client TEXT
);
";

/// Which audit kind an event is filed under.
pub fn kind_of(event: &AiEvent) -> AuditKind {
    match event {
        AiEvent::RunStarted { .. }
        | AiEvent::Paused { .. }
        | AiEvent::Resumed { .. }
        | AiEvent::RunEnded { .. } => AuditKind::AiRun,
        AiEvent::Call { .. } | AiEvent::Result { .. } => AuditKind::AiCall,
        AiEvent::Approval { .. } => AuditKind::AiApproval,
        AiEvent::Change { .. } => AuditKind::AiChange,
    }
}

pub(super) fn run_id_of(event: &AiEvent) -> &str {
    match event {
        AiEvent::RunStarted { run_id, .. }
        | AiEvent::Approval { run_id, .. }
        | AiEvent::Result { run_id, .. }
        | AiEvent::Change { run_id, .. }
        | AiEvent::Paused { run_id, .. }
        | AiEvent::Resumed { run_id, .. }
        | AiEvent::RunEnded { run_id, .. } => run_id,
        AiEvent::Call { call, .. } => &call.run_id,
    }
}

/// Forward an event already appended to the local audit chain to the team's
/// audit log (encrypted to the team audit key). No-op outside Teams. Called by
/// `audit::LocalAudit`.
///
/// It only queues: signing and encrypting need the team key, which is
/// available at the next `bssh teams sync` (or the gateway's own sync).
pub fn forward_event(config: &AppConfig, event: &AiEvent) -> Result<()> {
    super::teams_cache::forward_event(config, event)
}

/// Queue `event` for the next sync of `team_id`.
pub fn queue_event(
    db: &Database,
    team_id: Uuid,
    actor: AuditActor,
    entry_id: Option<Uuid>,
    event: &AiEvent,
) -> Result<()> {
    db.conn.execute_batch(PENDING_SCHEMA)?;
    db.conn.execute(
        "INSERT INTO ai_audit_pending (team_id, entry_id, kind, occurred_at, actor_json, detail_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            team_id.to_string(),
            entry_id.map(|e| e.to_string()),
            kind_str(kind_of(event)),
            Utc::now().to_rfc3339(),
            serde_json::to_string(&actor)?,
            serde_json::to_string(event)?,
        ],
    )?;
    Ok(())
}

/// Turn queued events of `team_id` into signed, encrypted audit events in the
/// device's chain (uploaded by the sync engine).
pub(crate) fn flush_pending(
    store: &TeamsStore,
    codec: &dyn VaultCodec,
    team_id: Uuid,
) -> Result<()> {
    let db = store.database();
    db.conn.execute_batch(PENDING_SCHEMA)?;
    type Row = (i64, Option<String>, String, String, String, String);
    let rows: Vec<Row> = {
        let mut stmt = db.conn.prepare(
            "SELECT id, entry_id, kind, occurred_at, actor_json, detail_json
             FROM ai_audit_pending WHERE team_id = ?1 ORDER BY id",
        )?;
        let rows = stmt.query_map([team_id.to_string()], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        })?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    if !rows.is_empty() {
        let tx = db.conn.unchecked_transaction()?;
        for (id, entry, kind, at, actor, detail) in rows {
            let kind = kind_from_str(&kind).ok_or_else(|| anyhow!("bad queued kind {kind}"))?;
            let at = DateTime::parse_from_rfc3339(&at)
                .map(|t| t.with_timezone(&Utc))
                .unwrap_or_else(|_| Utc::now());
            // Cap detail plaintext so sealed ciphertext stays <= 32 KiB server MAX_DETAIL_LEN.
            const MAX_DETAIL_PLAIN_BYTES: usize = 32 * 1024 - 16;
            let detail_bytes: Vec<u8> = if detail.len() <= MAX_DETAIL_PLAIN_BYTES {
                detail.into_bytes()
            } else {
                let cut = detail.floor_char_boundary(MAX_DETAIL_PLAIN_BYTES.saturating_sub(128));
                serde_json::to_vec(&serde_json::json!({
                    "truncated": true, "original_bytes": detail.len(), "prefix": &detail[..cut],
                }))?
            };
            TeamsStore::append_audit_event_in_tx(
                &tx,
                team_id,
                codec,
                AuditAppend {
                    kind,
                    entry_id: entry.as_deref().and_then(|e| Uuid::parse_str(e).ok()),
                    occurred_at: at,
                    actor: Some(serde_json::from_str(&actor)?),
                    detail: Some(&detail_bytes),
                },
            )?;
            tx.prepare_cached("DELETE FROM ai_audit_pending WHERE id = ?1")?
                .execute([id])?;
        }
        tx.commit()?;
    }
    Ok(())
}

/// Short text for a subject, for `bssh teams agent pending`.
pub fn describe(req: &ApprovalRequest) -> String {
    match &req.subject {
        ApprovalSubject::Call { call, .. } => format!(
            "{} on {}: {}",
            crate::services::ai::mcp::tools::name_str(call.tool),
            call.host.as_deref().unwrap_or("-"),
            call.command
                .as_deref()
                .or(call.path.as_deref())
                .unwrap_or("")
        ),
        ApprovalSubject::Plan {
            plan, plan_hash, ..
        } => format!(
            "change plan '{}' ({} steps, hash {})",
            plan.title,
            plan.steps.len(),
            &plan_hash[..plan_hash.len().min(12)]
        ),
        ApprovalSubject::Access {
            scope,
            reason,
            duration,
        } => {
            let mut parts = Vec::new();
            if !scope.tags.is_empty() {
                parts.push(format!("tags {}", scope.tags.join(", ")));
            }
            if !scope.hosts.is_empty() {
                parts.push(format!("hosts {}", scope.hosts.join(", ")));
            }
            format!("access for {duration} to {}: {reason}", parts.join(" · "))
        }
    }
}

#[cfg(test)]
#[path = "teams_tests.rs"]
mod tests;
