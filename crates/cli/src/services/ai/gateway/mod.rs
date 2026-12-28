//! bssh ai serve: MCP over streamable HTTP with bearer tokens, for unattended agents.
//!
//! The gateway runs one Teams agent identity (its credential, its admin-signed
//! policy, approvals relayed to admins). Clients present a short-lived token
//! from `bssh ai token`, signed with the agent's device key and scoped to that
//! agent and policy. Plain HTTP on localhost by default: put a reverse proxy
//! in front for TLS (nginx or caddy proxying to the loopback port).
//!
//! The MCP tools live in `mcp`; this file owns everything around them and mounts
//! them through the [`McpBackend`] seam (`mcp::RmcpBackend` in production).

use super::teams::{self, AgentContext, RelayBroker};
use super::types::{ApprovalBroker, Policy};
use crate::config::AppConfig;
use crate::services::teams::agent::{AgentCredential, AgentRuntime, VerifiedPolicy};
use crate::services::teams::crypto::{self, DeviceKeys};
use anyhow::{Context, Result, anyhow, bail};
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bssh_teams_proto::wire::{Fixed, PublicKey32};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use uuid::Uuid;

// ---------------------------------------------------------------- tokens

/// Signed over `TOKEN_DOMAIN ‖ payload JSON`, so a token signature can't be a signature for anything else.
const TOKEN_DOMAIN: &[u8] = b"bssh-ai/v1/gateway-token\0";
const TOKEN_PREFIX: &str = "bssh1";
pub const MAX_TTL: Duration = Duration::from_secs(24 * 3600);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenClaims {
    pub v: u8,
    pub team_id: Uuid,
    pub agent: String,
    pub device_id: Uuid,
    /// The policy the token is scoped to.
    pub policy: String,
    /// Unix seconds.
    pub iat: i64,
    pub exp: i64,
    pub jti: Uuid,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TokenError {
    #[error("malformed token")]
    Malformed,
    #[error("bad signature")]
    BadSignature,
    #[error("token expired")]
    Expired,
    #[error("token not valid yet")]
    NotYetValid,
    #[error("token is for another agent or policy")]
    WrongScope,
}

/// Parse `30s`, `15m`, `1h`, `2d`.
pub fn parse_ttl(s: &str) -> Result<Duration> {
    let s = s.trim();
    let (num, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len()));
    let n: u64 = num
        .parse()
        .map_err(|_| anyhow!("invalid duration '{s}' (use 30s, 15m, 1h, 2d)"))?;
    let mult: u64 = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        _ => bail!("invalid duration '{s}' (use 30s, 15m, 1h, 2d)"),
    };
    let secs = n
        .checked_mul(mult)
        .ok_or_else(|| anyhow!("duration '{s}' overflows"))?;
    let d = Duration::from_secs(secs);
    if d.is_zero() || d > MAX_TTL {
        bail!("a token lives from 1 second to 24 hours");
    }
    Ok(d)
}

/// Issue a token for the agent of `cred`, valid for `ttl` from `now` (unix seconds).
pub fn issue_token(cred: &AgentCredential, ttl: Duration, now: i64) -> Result<String> {
    if ttl.is_zero() || ttl > MAX_TTL {
        bail!("a token lives from 1 second to 24 hours");
    }
    let keys = cred.device_keys()?;
    sign_claims(
        &keys,
        &TokenClaims {
            v: 1,
            team_id: cred.team_id,
            agent: cred.agent_name.clone(),
            device_id: cred.device_id,
            policy: cred.policy.clone(),
            iat: now,
            exp: now + ttl.as_secs() as i64,
            jti: Uuid::new_v4(),
        },
    )
}

fn sign_claims(keys: &DeviceKeys, claims: &TokenClaims) -> Result<String> {
    let payload = serde_json::to_vec(claims)?;
    let mut msg = TOKEN_DOMAIN.to_vec();
    msg.extend_from_slice(&payload);
    let sig = crypto::sign_with(keys, &msg);
    Ok(format!(
        "{TOKEN_PREFIX}.{}.{}",
        URL_SAFE_NO_PAD.encode(&payload),
        URL_SAFE_NO_PAD.encode(sig.as_bytes())
    ))
}

/// What a gateway accepts: tokens signed by this agent's key, for this agent and policy.
#[derive(Debug, Clone)]
pub struct TokenVerifier {
    pub agent_key: PublicKey32,
    pub team_id: Uuid,
    pub agent: String,
    pub device_id: Uuid,
    pub policy: String,
}

impl TokenVerifier {
    pub fn for_credential(cred: &AgentCredential) -> Result<Self> {
        Ok(Self {
            agent_key: cred.device_keys()?.ed25519_public(),
            team_id: cred.team_id,
            agent: cred.agent_name.clone(),
            device_id: cred.device_id,
            policy: cred.policy.clone(),
        })
    }

    /// Small clock skew is tolerated on `iat` only; `exp` is exact.
    pub fn verify(&self, token: &str, now: i64) -> std::result::Result<TokenClaims, TokenError> {
        let mut parts = token.split('.');
        let (Some(prefix), Some(p), Some(s), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(TokenError::Malformed);
        };
        if prefix != TOKEN_PREFIX {
            return Err(TokenError::Malformed);
        }
        let payload = URL_SAFE_NO_PAD
            .decode(p)
            .map_err(|_| TokenError::Malformed)?;
        let sig: [u8; 64] = URL_SAFE_NO_PAD
            .decode(s)
            .map_err(|_| TokenError::Malformed)?
            .try_into()
            .map_err(|_| TokenError::Malformed)?;
        let mut msg = TOKEN_DOMAIN.to_vec();
        msg.extend_from_slice(&payload);
        if !crypto::verify_with(&self.agent_key, &msg, &Fixed(sig)) {
            return Err(TokenError::BadSignature);
        }
        let claims: TokenClaims =
            serde_json::from_slice(&payload).map_err(|_| TokenError::Malformed)?;
        if claims.v != 1 {
            return Err(TokenError::Malformed);
        }
        if claims.team_id != self.team_id
            || claims.device_id != self.device_id
            || claims.agent != self.agent
            || claims.policy != self.policy
        {
            return Err(TokenError::WrongScope);
        }
        if now >= claims.exp {
            return Err(TokenError::Expired);
        }
        if claims.iat > now.saturating_add(60)
            || claims.exp.saturating_sub(claims.iat) > MAX_TTL.as_secs() as i64
        {
            return Err(TokenError::NotYetValid);
        }
        Ok(claims)
    }
}

mod handlers;
mod server;

#[cfg(test)]
use handlers::json_error;
pub use handlers::{GatewayState, router};
#[cfg(test)]
pub use server::UnwiredMcp;
#[cfg(test)]
use server::untrusted_scope_tags_warning;
pub use server::{Bind, GatewayContext, McpBackend, ServeOptions, check_listen, serve};

#[cfg(test)]
mod tests;
