//! Approval relay, client side (bssh AI, Teams; PROTOCOL.md "Approval relay").
//!
//! An agent posts an approval request encrypted to the team's admin devices;
//! an admin decides it from their device; the agent only believes a decision
//! signed by an approver key it has pinned. The server queues the opaque
//! messages and never sees what is asked or decided.

mod client;
mod stream;

use super::client::{ClientResult, TeamsClient};
use super::crypto::{DeviceKeys, RelayTarget};
use crate::services::ai::types::{ApprovalRequest, Grant};
use async_trait::async_trait;
use bssh_teams_proto::api::{RelayAck, RelayKind, RelayMessage, RelayPoll};
use bssh_teams_proto::wire::PublicKey32;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// The server never keeps a message longer than this.
pub const MAX_RELAY_TTL: Duration = Duration::from_secs(3600);

/// A device whose keys are pinned: an admin approver, or an agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    pub device_id: Uuid,
    pub account_id: Uuid,
    /// Email of a human, or the agent's name.
    pub label: String,
    pub ed25519: PublicKey32,
    pub x25519: PublicKey32,
}

impl Peer {
    fn target(&self) -> RelayTarget {
        RelayTarget {
            device_id: self.device_id,
            x25519_public: self.x25519,
        }
    }
}

/// What the agent asks, as the admins see it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RelayRequestPayload {
    pub v: u8,
    /// The agent's name.
    pub agent: String,
    /// 1 for T2, 2 distinct admins for T3.
    pub required_approvals: u8,
    pub request: ApprovalRequest,
}

/// An admin's answer. `request_hash` binds it to the exact request bytes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RelayDecisionPayload {
    pub v: u8,
    pub request_id: Uuid,
    pub request_hash: String,
    pub approved: bool,
    /// The approver's email.
    pub by: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub grant: Option<Grant>,
    pub decided_at: DateTime<Utc>,
}

/// Wire access to the relay. [`TeamsClient`] is the production impl.
#[async_trait]
pub trait RelayTransport: Send + Sync {
    async fn post_relay(&self, team_id: Uuid, msg: &RelayMessage) -> ClientResult<RelayAck>;
    async fn poll_relay(
        &self,
        team_id: Uuid,
        kind: Option<RelayKind>,
        request_id: Option<Uuid>,
        after: u64,
        wait_secs: u64,
    ) -> ClientResult<RelayPoll>;
}

#[async_trait]
impl RelayTransport for TeamsClient {
    async fn post_relay(&self, team_id: Uuid, msg: &RelayMessage) -> ClientResult<RelayAck> {
        TeamsClient::post_relay(self, team_id, msg).await
    }

    async fn poll_relay(
        &self,
        team_id: Uuid,
        kind: Option<RelayKind>,
        request_id: Option<Uuid>,
        after: u64,
        wait_secs: u64,
    ) -> ClientResult<RelayPoll> {
        TeamsClient::poll_relay(self, team_id, kind, request_id, after, wait_secs).await
    }
}

/// SHA-256 hex of the exact plaintext request bytes.
pub fn request_hash(plaintext: &[u8]) -> String {
    Sha256::digest(plaintext)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// An admin's answer to an approval request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalAnswer {
    Approve,
    Deny,
}

/// What waiting for decisions ended with.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Approved {
        /// Approver emails, in the order their decisions arrived.
        by: Vec<String>,
        grant: Option<Grant>,
    },
    Denied {
        by: String,
        reason: Option<String>,
    },
    Expired,
}

/// A request as an admin device receives it, verified and decrypted.
#[derive(Debug, Clone)]
pub struct IncomingRequest {
    pub seq: u64,
    pub message_id: Uuid,
    pub relay_request_id: Uuid,
    pub sender: Peer,
    pub expires_at: DateTime<Utc>,
    pub payload: RelayRequestPayload,
    pub request_hash: String,
}

/// One device's connection to the relay of one team.
pub struct RelayEndpoint {
    pub team_id: Uuid,
    pub device_id: Uuid,
    pub keys: Arc<DeviceKeys>,
    pub transport: Arc<dyn RelayTransport>,
}

/// An in-memory relay for tests: one shared queue, one handle per device.
#[cfg(test)]
pub(crate) mod fake {
    use super::*;
    use crate::services::ai::types::{ApprovalSubject, Scope, Tier};
    use crate::services::teams::client::TeamsError;
    use std::sync::Mutex;
    use std::time::Instant;

    #[derive(Default)]
    pub struct FakeRelay {
        pub queue: Mutex<Vec<(u64, RelayMessage)>>,
        /// Fail the next N polls with a network error.
        pub fail_polls: Mutex<u32>,
    }

    pub struct Handle {
        pub relay: Arc<FakeRelay>,
        pub device_id: Uuid,
    }

    #[async_trait]
    impl RelayTransport for Handle {
        async fn post_relay(&self, _team: Uuid, msg: &RelayMessage) -> ClientResult<RelayAck> {
            let mut q = self.relay.queue.lock().unwrap();
            if let Some((seq, _)) = q.iter().find(|(_, m)| m.message_id == msg.message_id) {
                return Ok(RelayAck {
                    message_id: msg.message_id,
                    seq: *seq,
                });
            }
            let seq = q.len() as u64 + 1;
            q.push((seq, msg.clone()));
            Ok(RelayAck {
                message_id: msg.message_id,
                seq,
            })
        }

        async fn poll_relay(
            &self,
            _team: Uuid,
            kind: Option<RelayKind>,
            request_id: Option<Uuid>,
            after: u64,
            wait_secs: u64,
        ) -> ClientResult<RelayPoll> {
            {
                let mut f = self.relay.fail_polls.lock().unwrap();
                if *f > 0 {
                    *f -= 1;
                    return Err(TeamsError::Network("boom".into()));
                }
            }
            let started = Instant::now();
            loop {
                let found: Vec<_> = self
                    .relay
                    .queue
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(seq, m)| {
                        *seq > after
                            && m.expires_at > Utc::now()
                            && m.recipients.iter().any(|r| r.device_id == self.device_id)
                            && kind.is_none_or(|k| k == m.kind)
                            && request_id.is_none_or(|r| r == m.request_id)
                    })
                    .map(|(seq, m)| bssh_teams_proto::api::RelayEnvelope {
                        seq: *seq,
                        message: m.clone(),
                    })
                    .collect();
                if !found.is_empty() || started.elapsed() >= Duration::from_secs(wait_secs) {
                    let next = found.last().map_or(after, |e| e.seq);
                    return Ok(RelayPoll {
                        messages: found,
                        next,
                    });
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    }

    pub(crate) struct Cast {
        pub relay: Arc<FakeRelay>,
        pub team: Uuid,
        pub agent: (Peer, RelayEndpoint),
        pub admins: Vec<(Peer, RelayEndpoint)>,
    }

    pub(crate) fn peer(label: &str, account: Uuid, keys: &DeviceKeys) -> Peer {
        Peer {
            device_id: Uuid::new_v4(),
            account_id: account,
            label: label.into(),
            ed25519: keys.ed25519_public(),
            x25519: keys.x25519_public(),
        }
    }

    pub(crate) fn endpoint(
        relay: &Arc<FakeRelay>,
        team: Uuid,
        p: &Peer,
        keys: DeviceKeys,
    ) -> RelayEndpoint {
        RelayEndpoint {
            team_id: team,
            device_id: p.device_id,
            keys: Arc::new(keys),
            transport: Arc::new(Handle {
                relay: relay.clone(),
                device_id: p.device_id,
            }),
        }
    }

    pub(crate) fn cast(admin_accounts: &[(&str, Uuid)]) -> Cast {
        let relay = Arc::new(FakeRelay::default());
        let team = Uuid::new_v4();
        let ak = DeviceKeys::generate();
        let ap = peer("deployer", Uuid::new_v4(), &ak);
        let agent = (ap.clone(), endpoint(&relay, team, &ap, ak));
        let admins = admin_accounts
            .iter()
            .map(|(email, acct)| {
                let k = DeviceKeys::generate();
                let p = peer(email, *acct, &k);
                (p.clone(), endpoint(&relay, team, &p, k))
            })
            .collect();
        Cast {
            relay,
            team,
            agent,
            admins,
        }
    }

    pub(crate) fn approval(id: &str, tier: Tier) -> ApprovalRequest {
        ApprovalRequest {
            request_id: id.into(),
            run_id: "run-1".into(),
            client: "deployer".into(),
            tier,
            subject: ApprovalSubject::Access {
                scope: Scope::default(),
                reason: "restart nginx on web-1".into(),
                duration: "30m".into(),
            },
            created_at: Utc::now().to_rfc3339(),
            expires_at: (Utc::now() + chrono::Duration::minutes(5)).to_rfc3339(),
            reason: String::new(),
        }
    }
}

#[cfg(test)]
mod tests;
