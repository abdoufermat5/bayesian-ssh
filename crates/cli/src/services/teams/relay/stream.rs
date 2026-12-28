use super::{
    IncomingRequest, Peer, RelayDecisionPayload, RelayEndpoint, RelayRequestPayload, Verdict,
    request_hash,
};
use crate::services::teams::client::MAX_POLL_WAIT_SECS;
use crate::services::teams::crypto;
use anyhow::{Context, Result};
use bssh_teams_proto::api::RelayKind;
use chrono::Utc;
use std::time::{Duration, Instant};
use uuid::Uuid;

impl RelayEndpoint {
    /// Wait until `needed` distinct approver accounts approved, one denied, or `deadline`.
    ///
    /// Only decisions signed by a key in `approvers` count; anything else is
    /// ignored (logged), as is a decision for another request or hash.
    pub async fn wait_verdict(
        &self,
        relay_request_id: Uuid,
        hash: &str,
        approvers: &[Peer],
        needed: usize,
        deadline: Instant,
    ) -> Result<Verdict> {
        let mut after = 0u64;
        let mut approved: Vec<(Uuid, String)> = Vec::new();
        let mut grant = None;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(Verdict::Expired);
            }
            let wait = remaining.as_secs().clamp(0, MAX_POLL_WAIT_SECS);
            let poll = match self
                .transport
                .poll_relay(
                    self.team_id,
                    Some(RelayKind::Decision),
                    Some(relay_request_id),
                    after,
                    wait,
                )
                .await
            {
                Ok(p) => p,
                Err(e) if e.is_transient() => {
                    tracing::warn!("relay poll failed, retrying: {e}");
                    tokio::time::sleep(Duration::from_secs(2).min(remaining)).await;
                    continue;
                }
                Err(e) => return Err(e).context("waiting for the approval decision"),
            };
            after = poll.next.max(after);
            for env in poll.messages {
                let m = env.message;
                let Some(peer) = approvers.iter().find(|p| p.device_id == m.sender_device_id)
                else {
                    tracing::warn!("ignoring a decision from an unpinned device");
                    continue;
                };
                if m.team_id != self.team_id
                    || m.kind != RelayKind::Decision
                    || m.request_id != relay_request_id
                    || m.expires_at <= Utc::now()
                {
                    continue;
                }
                let plain = match crypto::open_relay(&m, self.device_id, &self.keys, &peer.ed25519)
                {
                    Ok(p) => p,
                    Err(e) => {
                        tracing::warn!("ignoring a decision that does not verify: {e}");
                        continue;
                    }
                };
                let Ok(d) = serde_json::from_slice::<RelayDecisionPayload>(&plain) else {
                    tracing::warn!("ignoring an unreadable decision");
                    continue;
                };
                if d.request_id != relay_request_id || d.request_hash != hash {
                    tracing::warn!("ignoring a decision for a different request");
                    continue;
                }
                if !d.approved {
                    return Ok(Verdict::Denied {
                        by: peer.label.clone(),
                        reason: d.reason,
                    });
                }
                if !approved.iter().any(|(acct, _)| *acct == peer.account_id) {
                    grant = if approved.is_empty() {
                        d.grant
                    } else if grant == d.grant {
                        grant
                    } else {
                        None
                    };
                    approved.push((peer.account_id, peer.label.clone()));
                }
                if approved.len() >= needed {
                    return Ok(Verdict::Approved {
                        by: approved.into_iter().map(|(_, l)| l).collect(),
                        grant,
                    });
                }
            }
        }
    }

    /// Admin side: fetch requests addressed to this device with `seq > after`.
    /// `senders` are the agent devices whose requests are accepted.
    pub async fn pending_requests(
        &self,
        senders: &[Peer],
        after: u64,
        wait_secs: u64,
    ) -> Result<(Vec<IncomingRequest>, u64)> {
        let poll = self
            .transport
            .poll_relay(
                self.team_id,
                Some(RelayKind::Request),
                None,
                after,
                wait_secs,
            )
            .await
            .context("fetching approval requests")?;
        let mut out = Vec::new();
        let now = Utc::now();
        for env in poll.messages {
            let m = env.message;
            if m.team_id != self.team_id || m.kind != RelayKind::Request || m.expires_at <= now {
                continue;
            }
            let Some(sender) = senders.iter().find(|p| p.device_id == m.sender_device_id) else {
                tracing::warn!("ignoring a request from an unknown device");
                continue;
            };
            let Ok(plain) = crypto::open_relay(&m, self.device_id, &self.keys, &sender.ed25519)
            else {
                tracing::warn!("ignoring a request that does not verify");
                continue;
            };
            let Ok(payload) = serde_json::from_slice::<RelayRequestPayload>(&plain) else {
                continue;
            };
            out.push(IncomingRequest {
                seq: env.seq,
                message_id: m.message_id,
                relay_request_id: m.request_id,
                sender: sender.clone(),
                expires_at: m.expires_at,
                request_hash: request_hash(&plain),
                payload,
            });
        }
        Ok((out, poll.next))
    }
}
