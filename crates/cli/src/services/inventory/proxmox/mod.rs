//! Proxmox VE cluster-aware inventory provider and guest power/snapshot actions.
//!
//! Supports both API token authentication (`PVEAPIToken=<token_id>=<secret>`)
//! and username/password ticket authentication (`POST /api2/json/access/ticket`).
//! When guest agent / LXC interface discovery yields no non-loopback IP, the
//! discovered host uses `pve://<node>/<kind>/<vmid>` so the out-of-band
//! `termproxy` console transport remains usable.

mod client;
mod parsers;
#[cfg(test)]
mod tests;

pub use client::execute_action;
pub(crate) use client::{authenticate, block_on_sync, build_http_client};
pub use parsers::{parse_cluster_resources, parse_lxc_interfaces, parse_qemu_agent_interfaces};

use super::{InventoryProvider, config_bool, config_str};
use crate::models::{DiscoveredHost, Source};
use anyhow::{Result, anyhow, bail};
use reqwest::header::{AUTHORIZATION, COOKIE};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Proxmox guest virtualization kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PveGuestKind {
    Qemu,
    Lxc,
}

impl PveGuestKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Qemu => "qemu",
            Self::Lxc => "lxc",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "qemu" => Some(Self::Qemu),
            "lxc" => Some(Self::Lxc),
            _ => None,
        }
    }
}

impl fmt::Display for PveGuestKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Power and snapshot actions executable against a Proxmox VE guest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProxmoxAction {
    Start,
    Shutdown,
    Reboot,
    Snapshot {
        name: String,
        description: Option<String>,
    },
}

/// Connection configuration for a Proxmox VE API endpoint.
///
/// Secrets (`token_secret`, `password`) are redacted in `Debug` output.
#[derive(Clone, Serialize, Deserialize)]
pub struct ProxmoxConfig {
    pub endpoint: String,
    pub token_id: Option<String>,
    pub token_secret: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub node_filter: Option<String>,
    pub include_stopped: bool,
    pub insecure_tls: bool,
    pub default_user: Option<String>,
}

impl fmt::Debug for ProxmoxConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProxmoxConfig")
            .field("endpoint", &self.endpoint)
            .field("token_id", &self.token_id)
            .field(
                "token_secret",
                &self.token_secret.as_ref().map(|_| "[REDACTED]"),
            )
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "[REDACTED]"))
            .field("node_filter", &self.node_filter)
            .field("include_stopped", &self.include_stopped)
            .field("insecure_tls", &self.insecure_tls)
            .field("default_user", &self.default_user)
            .finish()
    }
}

impl ProxmoxConfig {
    /// Extract configuration from a [`Source`] JSON config object.
    pub fn from_source(source: &Source) -> Result<Self> {
        let endpoint = config_str(&source.config, "endpoint")
            .ok_or_else(|| anyhow!("proxmox source '{}' is missing 'endpoint'", source.name))?;
        let token_id = config_str(&source.config, "token_id");
        let token_secret = config_str(&source.config, "token_secret");
        let username = config_str(&source.config, "username");
        let password = config_str(&source.config, "password");

        let has_token = token_id.is_some() && token_secret.is_some();
        let has_ticket = username.is_some() && password.is_some();
        if !has_token && !has_ticket {
            bail!(
                "proxmox source '{}' requires either 'token_id'+'token_secret' or 'username'+'password'",
                source.name
            );
        }

        Ok(Self {
            endpoint: endpoint.trim_end_matches('/').to_string(),
            token_id,
            token_secret,
            username,
            password,
            node_filter: config_str(&source.config, "node_filter"),
            include_stopped: config_bool(&source.config, "include_stopped"),
            insecure_tls: config_bool(&source.config, "insecure_tls"),
            default_user: config_str(&source.config, "default_user")
                .or_else(|| config_str(&source.config, "user")),
        })
    }

    pub(crate) fn base_url(&self) -> &str {
        self.endpoint.trim_end_matches('/')
    }
}

/// Parsed guest record from `/api2/json/cluster/resources?type=vm`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClusterVmResource {
    pub node: String,
    pub kind: PveGuestKind,
    pub vmid: u32,
    pub name: String,
    pub status: String,
    pub tags: Vec<String>,
    pub template: bool,
}

/// Proxmox VE authentication credentials resolved for HTTP requests.
#[derive(Clone)]
pub(crate) enum ProxmoxAuth {
    ApiToken { header_value: String },
    Ticket { ticket: String, csrf_token: String },
}

impl fmt::Debug for ProxmoxAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ApiToken { .. } => f.write_str("ProxmoxAuth::ApiToken([REDACTED])"),
            Self::Ticket { .. } => f.write_str("ProxmoxAuth::Ticket([REDACTED])"),
        }
    }
}

impl ProxmoxAuth {
    pub(crate) fn apply(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match self {
            Self::ApiToken { header_value } => req.header(AUTHORIZATION, header_value),
            Self::Ticket { ticket, csrf_token } => req
                .header(COOKIE, format!("PVEAuthCookie={ticket}"))
                .header("CSRFPreventionToken", csrf_token),
        }
    }

    pub(crate) fn is_mutating_requires_csrf(&self) -> bool {
        matches!(self, Self::Ticket { .. })
    }
}

pub struct ProxmoxProvider;

impl InventoryProvider for ProxmoxProvider {
    fn fetch(&self, source: &Source) -> Result<Vec<DiscoveredHost>> {
        let cfg = ProxmoxConfig::from_source(source)?;
        block_on_sync(async move { client::fetch_async(&cfg).await })
    }
}
