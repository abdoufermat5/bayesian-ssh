//! Proxmox VE cluster-aware inventory provider.
//!
//! Supports both API token authentication (`PVEAPIToken=<token_id>=<secret>`)
//! and username/password ticket authentication (`POST /api2/json/access/ticket`).
//! Discovers PVE host nodes as well as QEMU VMs and LXC containers. When guest
//! agent / LXC interface / cloud-init discovery yields no usable IP, the
//! discovered host uses `pve://<node>/<kind>/<vmid>` so the out-of-band
//! `termproxy` console transport remains usable.

mod client;
mod parsers;
#[cfg(test)]
mod tests;

pub(crate) use client::{authenticate, block_on_sync};
pub use parsers::{
    ClusterNodeResource, ClusterStatusInfo, parse_cluster_nodes, parse_cluster_resources,
    parse_cluster_status, parse_lxc_interface_candidates, parse_lxc_interfaces,
    parse_qemu_agent_interface_candidates, parse_qemu_agent_interfaces,
};

use super::discover::SourceTestResult;
use super::secrets::SourceSecretStore;
use super::tls::TlsPolicy;
use super::{InventoryProvider, config_bool, config_str, config_strings};
use crate::models::{DiscoveredHost, Source};
use anyhow::{Result, anyhow, bail};
use reqwest::header::{AUTHORIZATION, COOKIE};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Proxmox resource kind used by discovery and `termproxy` console URIs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PveGuestKind {
    Qemu,
    Lxc,
    Node,
}

impl PveGuestKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Qemu => "qemu",
            Self::Lxc => "lxc",
            Self::Node => "node",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "qemu" => Some(Self::Qemu),
            "lxc" => Some(Self::Lxc),
            "node" => Some(Self::Node),
            _ => None,
        }
    }
}

impl fmt::Display for PveGuestKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Connection configuration for a Proxmox VE API endpoint.
///
/// Secrets (`token_secret`, `password`) are redacted in `Debug` output.
#[derive(Clone, Serialize, Deserialize)]
pub struct ProxmoxConfig {
    pub endpoint: String,
    #[serde(default)]
    pub fallback_endpoints: Vec<String>,
    pub token_id: Option<String>,
    pub token_secret: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub node_filter: Option<String>,
    pub include_stopped: bool,
    pub insecure_tls: bool,
    #[serde(skip)]
    pub tls_policy: TlsPolicy,
    pub preferred_cidr: Option<String>,
    pub preferred_interface: Option<String>,
    #[serde(default)]
    pub jump_via_hypervisor: bool,
    pub default_user: Option<String>,
}

impl fmt::Debug for ProxmoxConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProxmoxConfig")
            .field("endpoint", &self.endpoint)
            .field("fallback_endpoints", &self.fallback_endpoints)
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
            .field("tls_policy", &self.tls_policy)
            .field("preferred_cidr", &self.preferred_cidr)
            .field("preferred_interface", &self.preferred_interface)
            .field("jump_via_hypervisor", &self.jump_via_hypervisor)
            .field("default_user", &self.default_user)
            .finish()
    }
}

impl ProxmoxConfig {
    /// Extract configuration from a [`Source`] JSON config object.
    ///
    /// Resolves `token_secret` and `password` through [`SourceSecretStore`]
    /// (`secret:...`, `env:...`, or legacy plaintext).
    pub fn from_source(source: &Source) -> Result<Self> {
        let endpoint = config_str(&source.config, "endpoint")
            .ok_or_else(|| anyhow!("proxmox source '{}' is missing 'endpoint'", source.name))?
            .trim_end_matches('/')
            .to_string();

        let fallback_endpoints = normalize_endpoints(
            &endpoint,
            config_strings(&source.config, "fallback_endpoints"),
        );

        let tls_policy = TlsPolicy::from_config(&source.config)?;
        let insecure_tls = tls_policy.is_insecure();

        let secret_store = SourceSecretStore::new();
        let auth_mode =
            config_str(&source.config, "auth_mode").map(|s| s.trim().to_ascii_lowercase());

        let (token_id, token_secret, username, password) = match auth_mode.as_deref() {
            Some("token") => {
                let tid = config_str(&source.config, "token_id");
                let tsec = secret_store
                    .resolve_config_secret(source.id, &source.config, "token_secret")?
                    .map(|z| z.to_string());
                if tid.is_none() || tsec.is_none() {
                    bail!(
                        "proxmox source '{}' with auth_mode 'token' requires 'token_id' and 'token_secret'",
                        source.name
                    );
                }
                (tid, tsec, None, None)
            }
            Some("password" | "ticket") => {
                let user = config_str(&source.config, "username");
                let pass = secret_store
                    .resolve_config_secret(source.id, &source.config, "password")?
                    .map(|z| z.to_string());
                if user.is_none() || pass.is_none() {
                    bail!(
                        "proxmox source '{}' with auth_mode 'password' requires 'username' and 'password'",
                        source.name
                    );
                }
                (None, None, user, pass)
            }
            Some(other) => {
                bail!(
                    "proxmox source '{}' has unsupported auth_mode '{other}'; expected 'token' or 'password'",
                    source.name
                );
            }
            None => {
                let tid = config_str(&source.config, "token_id");
                let tsec = if tid.is_some() {
                    secret_store
                        .resolve_config_secret(source.id, &source.config, "token_secret")?
                        .map(|z| z.to_string())
                } else {
                    None
                };
                let user = config_str(&source.config, "username");
                let pass = if user.is_some() {
                    secret_store
                        .resolve_config_secret(source.id, &source.config, "password")?
                        .map(|z| z.to_string())
                } else {
                    None
                };
                let has_token = tid.is_some() && tsec.is_some();
                let has_ticket = user.is_some() && pass.is_some();
                if !has_token && !has_ticket {
                    bail!(
                        "proxmox source '{}' requires either 'token_id'+'token_secret' or 'username'+'password'",
                        source.name
                    );
                }
                (tid, tsec, user, pass)
            }
        };

        let include_stopped = source
            .config
            .get("include_stopped")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true);

        Ok(Self {
            endpoint,
            fallback_endpoints,
            token_id,
            token_secret,
            username,
            password,
            node_filter: config_str(&source.config, "node_filter"),
            include_stopped,
            insecure_tls,
            tls_policy,
            preferred_cidr: config_str(&source.config, "preferred_cidr"),
            preferred_interface: config_str(&source.config, "preferred_interface"),
            jump_via_hypervisor: config_bool(&source.config, "jump_via_hypervisor"),
            default_user: config_str(&source.config, "default_user")
                .or_else(|| config_str(&source.config, "user")),
        })
    }

    /// Build a [`ProxmoxConfig`] from `PVE_*` environment variables.
    pub fn from_env() -> Result<Self> {
        Self::from_env_with(|key| std::env::var(key).ok())
    }

    /// Deterministic environment lookup helper for [`ProxmoxConfig::from_env`].
    pub(crate) fn from_env_with(get: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let non_empty = |key: &str| get(key).filter(|v| !v.trim().is_empty());
        let endpoint = non_empty("PVE_ENDPOINT")
            .ok_or_else(|| anyhow!("PVE_ENDPOINT environment variable is not set"))?
            .trim_end_matches('/')
            .to_string();

        let fallback_raw = non_empty("PVE_FALLBACK_ENDPOINTS")
            .map(|s| s.split(',').map(str::to_owned).collect::<Vec<_>>())
            .unwrap_or_default();
        let fallback_endpoints = normalize_endpoints(&endpoint, fallback_raw);

        let insecure_flag = non_empty("PVE_INSECURE_TLS").is_some_and(|v| {
            matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes")
        });
        let tls_policy = if insecure_flag {
            TlsPolicy::Insecure
        } else if let Some(fp) = non_empty("PVE_CERT_FINGERPRINT") {
            TlsPolicy::PinFingerprint(TlsPolicy::normalize_fingerprint(&fp)?)
        } else if let Some(ca) = non_empty("PVE_CA_CERT") {
            TlsPolicy::CustomCa(super::expand_tilde(&ca))
        } else {
            TlsPolicy::Verify
        };
        let insecure_tls = tls_policy.is_insecure();

        let jump_via_hypervisor = non_empty("PVE_JUMP_VIA_HYPERVISOR").is_some_and(|v| {
            matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes")
        });

        Ok(Self {
            endpoint,
            fallback_endpoints,
            token_id: non_empty("PVE_TOKEN_ID"),
            token_secret: non_empty("PVE_TOKEN_SECRET"),
            username: non_empty("PVE_USER"),
            password: non_empty("PVE_PASSWORD"),
            node_filter: non_empty("PVE_NODE_FILTER"),
            include_stopped: true,
            insecure_tls,
            tls_policy,
            preferred_cidr: non_empty("PVE_PREFERRED_CIDR"),
            preferred_interface: non_empty("PVE_PREFERRED_INTERFACE"),
            jump_via_hypervisor,
            default_user: non_empty("PVE_DEFAULT_USER"),
        })
    }

    pub(crate) fn base_url(&self) -> &str {
        self.endpoint.trim_end_matches('/')
    }

    /// Return primary + fallback endpoints, deduplicated and trimmed.
    pub(crate) fn candidate_endpoints(&self) -> Vec<String> {
        let primary = self.base_url().to_string();
        let mut out = vec![primary.clone()];
        out.extend(normalize_endpoints(
            &primary,
            self.fallback_endpoints.clone(),
        ));
        out
    }

    /// Return the effective [`TlsPolicy`], honoring legacy `insecure_tls: true`
    /// when `tls_policy` was left at its default.
    pub(crate) fn effective_tls_policy(&self) -> TlsPolicy {
        if self.insecure_tls && matches!(self.tls_policy, TlsPolicy::Verify) {
            TlsPolicy::Insecure
        } else {
            self.tls_policy.clone()
        }
    }

    /// Construct a failover API base URL for a cluster member IP/host, reusing
    /// the scheme and port from `self.endpoint` (defaulting to `https` and `8006`).
    pub(crate) fn endpoint_for_host(&self, host: &str) -> String {
        let parsed = reqwest::Url::parse(self.base_url()).ok();
        let scheme = parsed.as_ref().map_or("https", reqwest::Url::scheme);
        let port = parsed
            .as_ref()
            .and_then(reqwest::Url::port_or_known_default)
            .unwrap_or(8006);
        let clean = host.trim().trim_start_matches('[').trim_end_matches(']');
        if clean.contains(':') {
            format!("{scheme}://[{clean}]:{port}")
        } else {
            format!("{scheme}://{clean}:{port}")
        }
    }
}

fn normalize_endpoints(primary: &str, raw: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for entry in raw {
        let trimmed = entry.trim().trim_end_matches('/');
        if trimmed.is_empty() || trimmed == primary || out.iter().any(|s: &String| s == trimmed) {
            continue;
        }
        out.push(trimmed.to_string());
    }
    out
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
    pub pool: Option<String>,
    pub cpus: Option<u32>,
    pub memory_mb: Option<u64>,
    pub template: bool,
}

/// Proxmox VE authentication credentials resolved for HTTP/WebSocket requests.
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
}

pub struct ProxmoxProvider;

impl InventoryProvider for ProxmoxProvider {
    fn fetch(&self, source: &Source) -> Result<Vec<DiscoveredHost>> {
        let cfg = ProxmoxConfig::from_source(source)?;
        block_on_sync(async move { client::fetch_async(&cfg).await })
    }

    fn test_connection(&self, source: &Source) -> Result<SourceTestResult> {
        let cfg = ProxmoxConfig::from_source(source)?;
        block_on_sync(async move { client::test_connection_async(&cfg).await })
    }
}
