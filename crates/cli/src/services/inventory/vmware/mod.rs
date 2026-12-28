//! VMware vSphere / vCenter REST API inventory provider.
//!
//! Authenticates via `POST /api/session` (vSphere 7.0 U2+/8.0) with automatic
//! fallback to the legacy `POST /rest/com/vmware/cis/session` endpoint.
//! Discovers ESXi host nodes (best-effort) and virtual machines with parallel
//! guest IP lookup filtered via [`super::ip_filter`]. Falls back to
//! `vsphere://<host>/<vm>` so out-of-band serial/WebMKS rescue consoles remain
//! reachable even when VMware Tools is absent.

mod client;
mod parse;

pub(crate) use self::client::{build_http_client, create_session};
use self::client::{fetch_async, test_connection_async};
pub use self::parse::{
    parse_guest_interfaces, parse_guest_ip_candidates, parse_vcenter_hosts, parse_vcenter_vms,
};

use super::discover::SourceTestResult;
use super::proxmox::block_on_sync;
use super::secrets::SourceSecretStore;
use super::tls::TlsPolicy;
use super::{InventoryProvider, config_bool, config_str};
use crate::models::{DiscoveredHost, Source};
use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use std::time::Duration;

const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
const TLS_PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const GUEST_IP_CONCURRENCY: usize = 12;
pub const SESSION_HEADER: &str = "vmware-api-session-id";

/// Connection configuration for a VMware vCenter REST endpoint.
///
/// `password` is redacted in `Debug` output.
#[derive(Clone, Serialize, Deserialize)]
pub struct VmwareConfig {
    pub endpoint: String,
    pub username: String,
    pub password: String,
    pub insecure_tls: bool,
    #[serde(skip)]
    pub tls_policy: TlsPolicy,
    pub include_powered_off: bool,
    pub default_user: Option<String>,
    pub preferred_cidr: Option<String>,
    pub preferred_interface: Option<String>,
    pub jump_via_hypervisor: bool,
}

impl fmt::Debug for VmwareConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VmwareConfig")
            .field("endpoint", &self.endpoint)
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .field("insecure_tls", &self.insecure_tls)
            .field("tls_policy", &self.tls_policy)
            .field("include_powered_off", &self.include_powered_off)
            .field("default_user", &self.default_user)
            .field("preferred_cidr", &self.preferred_cidr)
            .field("preferred_interface", &self.preferred_interface)
            .field("jump_via_hypervisor", &self.jump_via_hypervisor)
            .finish()
    }
}

impl VmwareConfig {
    pub fn from_source(source: &Source) -> Result<Self> {
        let endpoint = config_str(&source.config, "endpoint")
            .ok_or_else(|| anyhow!("vmware source '{}' is missing 'endpoint'", source.name))?;
        let username = config_str(&source.config, "username")
            .ok_or_else(|| anyhow!("vmware source '{}' is missing 'username'", source.name))?;
        let password = SourceSecretStore::new()
            .resolve_config_secret(source.id, &source.config, "password")?
            .map(|secret| secret.as_str().to_owned())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow!("vmware source '{}' is missing 'password'", source.name))?;
        let tls_policy = TlsPolicy::from_config(&source.config)?;
        let include_powered_off = source
            .config
            .get("include_powered_off")
            .and_then(Value::as_bool)
            .unwrap_or(true);

        Ok(Self {
            endpoint: endpoint.trim_end_matches('/').to_string(),
            username,
            password,
            insecure_tls: tls_policy.is_insecure(),
            tls_policy,
            include_powered_off,
            default_user: config_str(&source.config, "default_user")
                .or_else(|| config_str(&source.config, "user")),
            preferred_cidr: config_str(&source.config, "preferred_cidr"),
            preferred_interface: config_str(&source.config, "preferred_interface")
                .or_else(|| config_str(&source.config, "preferred_iface")),
            jump_via_hypervisor: config_bool(&source.config, "jump_via_hypervisor"),
        })
    }

    pub(crate) fn base_url(&self) -> &str {
        self.endpoint.trim_end_matches('/')
    }

    /// Host (and optional port) component for fallback `vsphere://<host>/<vm>` URIs.
    pub(crate) fn endpoint_host(&self) -> String {
        reqwest::Url::parse(&self.endpoint)
            .ok()
            .and_then(|u| {
                let host = u.host_str()?;
                match u.port() {
                    Some(port) => Some(format!("{host}:{port}")),
                    None => Some(host.to_string()),
                }
            })
            .unwrap_or_else(|| {
                self.endpoint
                    .trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .trim_end_matches('/')
                    .to_string()
            })
    }
}

/// Parsed ESXi host entry from `GET /api/vcenter/host`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VcenterHost {
    pub host: String,
    pub name: String,
    pub connection_state: Option<String>,
    pub power_state: Option<String>,
}

/// Parsed VM entry from `GET /api/vcenter/vm`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VcenterVm {
    pub vm: String,
    pub name: String,
    pub power_state: String,
    pub cpu_count: Option<u64>,
    pub memory_size_mib: Option<u64>,
}

pub struct VmwareProvider;

impl InventoryProvider for VmwareProvider {
    fn fetch(&self, source: &Source) -> Result<Vec<DiscoveredHost>> {
        let cfg = VmwareConfig::from_source(source)?;
        block_on_sync(async move { fetch_async(&cfg).await })
    }

    fn test_connection(&self, source: &Source) -> Result<SourceTestResult> {
        let cfg = VmwareConfig::from_source(source)?;
        block_on_sync(async move { test_connection_async(&cfg).await })
    }
}

#[cfg(test)]
mod tests;
