use super::{
    ApprovalAnswer, IncomingRequest, MAX_RELAY_TTL, Peer, RelayDecisionPayload, RelayEndpoint,
    RelayRequestPayload, request_hash,
};
use crate::services::ai::types::Grant;
use crate::services::teams::crypto::{self, RelayDraft, RelayTarget};
use anyhow::{Context, Result, anyhow, bail};
use bssh_teams_proto::api::RelayKind;
use chrono::Utc;
use std::collections::BTreeSet;
use std::time::Duration;
use uuid::Uuid;

impl RelayEndpoint {
    /// Post an approval request to `admins`. Returns the relay request id and the hash decisions must carry.
    pub async fn send_request(
        &self,
        relay_request_id: Uuid,
        payload: &RelayRequestPayload,
        admins: &[Peer],
        ttl: Duration,
    ) -> Result<String> {
        if admins.is_empty() {
            bail!("no admin device is pinned to receive approval requests");
        }
        let plain = serde_json::to_vec(payload)?;
        let now = Utc::now();
        let ttl = ttl.min(MAX_RELAY_TTL);
        let targets: Vec<RelayTarget> = admins.iter().map(Peer::target).collect();
        let msg = crypto::seal_relay(
            &RelayDraft {
                team_id: self.team_id,
                request_id: relay_request_id,
                kind: RelayKind::Request,
                sender_device_id: self.device_id,
                created_at: now,
                expires_at: now + chrono::Duration::from_std(ttl)?,
            },
            &plain,
            &targets,
            &self.keys,
        )?;
        self.transport
            .post_relay(self.team_id, &msg)
            .await
            .context("posting the approval request")?;
        Ok(request_hash(&plain))
    }

    /// Admin side: decisions already taken on requests (by any admin), so a
    /// pending list can hide what is done.
    pub async fn seen_decisions(&self, approvers: &[Peer]) -> Result<BTreeSet<(Uuid, Uuid)>> {
        let poll = self
            .transport
            .poll_relay(self.team_id, Some(RelayKind::Decision), None, 0, 0)
            .await?;
        let mut out = BTreeSet::new();
        let now = Utc::now();
        for env in poll.messages {
            let m = env.message;
            if m.team_id != self.team_id || m.kind != RelayKind::Decision || m.expires_at <= now {
                continue;
            }
            let Some(p) = approvers.iter().find(|p| p.device_id == m.sender_device_id) else {
                continue;
            };
            if let Ok(plain) = crypto::open_relay(&m, self.device_id, &self.keys, &p.ed25519)
                && serde_json::from_slice::<RelayDecisionPayload>(&plain).is_ok()
            {
                out.insert((m.request_id, p.account_id));
            }
        }
        Ok(out)
    }

    /// Admin side: answer `req`, encrypted to the agent and the other admins.
    pub async fn send_decision(
        &self,
        req: &IncomingRequest,
        answer: ApprovalAnswer,
        by_email: &str,
        reason: Option<String>,
        grant: Option<Grant>,
        other_admins: &[Peer],
    ) -> Result<()> {
        let now = Utc::now();
        let payload = RelayDecisionPayload {
            v: 1,
            request_id: req.relay_request_id,
            request_hash: req.request_hash.clone(),
            approved: answer == ApprovalAnswer::Approve,
            by: by_email.to_string(),
            reason,
            grant,
            decided_at: now,
        };
        let mut targets = vec![req.sender.target()];
        targets.extend(
            other_admins
                .iter()
                .filter(|p| p.device_id != self.device_id && p.device_id != req.sender.device_id)
                .map(Peer::target),
        );
        // Live until the request itself expires, so every recipient sees it.
        let expires = req
            .expires_at
            .min(now + chrono::Duration::from_std(MAX_RELAY_TTL)?);
        if expires <= now {
            return Err(anyhow!("that request has expired"));
        }
        let msg = crypto::seal_relay(
            &RelayDraft {
                team_id: self.team_id,
                request_id: req.relay_request_id,
                kind: RelayKind::Decision,
                sender_device_id: self.device_id,
                created_at: now,
                expires_at: expires,
            },
            &serde_json::to_vec(&payload)?,
            &targets,
            &self.keys,
        )?;
        self.transport
            .post_relay(self.team_id, &msg)
            .await
            .context("posting the decision")?;
        Ok(())
    }
}
