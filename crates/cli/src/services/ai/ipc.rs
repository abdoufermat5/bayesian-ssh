//! Local control socket: `bssh ai mcp` (server) <-> desktop app, `bssh ai approve`,
//! `bssh ai stop` (clients). Unix socket `<ai_dir>/control.sock`, mode 0600,
//! newline-delimited JSON, one `ClientMsg` or `ServerMsg` per line.
//!
//! Several `bssh ai mcp` processes may run at once (one per agent): each binds
//! `<ai_dir>/runs/<run_id>.sock`, and `control.sock` is not used. Clients list
//! `<ai_dir>/runs/*.sock` and connect to each.

use super::types::{AiEvent, ApprovalOutcome, ApprovalRequest, Grant};
use serde::{Deserialize, Serialize};

/// Bumped on any breaking change to the messages below.
pub const IPC_VERSION: u32 = 1;

/// Structured payload carried in `AiEvent::Call` (`tool: handoff_session`) over the AI IPC
/// event stream and signed audit log. Desktop and CLI watchers surface this as an operator
/// handoff notification without auto-executing `suggested_command`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoffPayload {
    pub handoff_id: String,
    pub run_id: String,
    pub host: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_command: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMsg {
    Hello {
        version: u32,
        client: String,
    },
    /// Start receiving `ServerMsg::Event` for every new event.
    Subscribe,
    ListPending,
    /// Active grants of this run (answered with `ServerMsg::Grants`).
    ListGrants,
    /// Answer a request. The server checks it: a grant is narrowed to the request (tool,
    /// exact host, this run, server id, at most 8 h), and a two-person request never
    /// completes from local approvals — those all count as one person.
    Decide {
        request_id: String,
        outcome: ApprovalOutcome,
    },
    RevokeGrant {
        grant_id: String,
    },
    /// Clear a circuit-breaker pause. Fails when the run was stopped (stop is final).
    Resume {
        /// Who resumed it, for the audit trail.
        by: String,
    },
    Stop {
        reason: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMsg {
    Hello {
        version: u32,
        run_id: String,
        client: String,
        policy: String,
        started_at: String,
        /// Absent from older servers.
        #[serde(default)]
        on_behalf_of: String,
        #[serde(default)]
        hosts: Vec<String>,
    },
    Pending {
        requests: Vec<ApprovalRequest>,
    },
    /// A new approval is waiting (also delivered without Subscribe).
    NewRequest {
        request: ApprovalRequest,
    },
    Event {
        event: AiEvent,
    },
    Grants {
        grants: Vec<Grant>,
    },
    Ok,
    Error {
        message: String,
    },
}
