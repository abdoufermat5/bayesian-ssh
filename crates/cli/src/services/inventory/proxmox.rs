//! Proxmox VE cluster-aware inventory provider and guest power/snapshot actions.
//!
//! Supports both API token authentication (`PVEAPIToken=<token_id>=<secret>`)
//! and username/password ticket authentication (`POST /api2/json/access/ticket`).
//! When guest agent / LXC interface discovery yields no non-loopback IP, the
//! discovered host uses `pve://<node>/<kind>/<vmid>` so the out-of-band
//! `termproxy` console transport remains usable.

use super::{InventoryProvider, config_bool, config_str};
use crate::models::{DiscoveredHost, Source};
use anyhow::{Context, Result, anyhow, bail};
use reqwest::header::{AUTHORIZATION, COOKIE};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use std::time::Duration;

const HTTP_TIMEOUT: Duration = Duration::from_secs(20);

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
        block_on_sync(async move { fetch_async(&cfg).await })
    }
}

/// Run an async future from a sync `InventoryProvider::fetch` method without
/// panicking regardless of whether a Tokio runtime is already active.
pub(crate) fn block_on_sync<F, T>(fut: F) -> Result<T>
where
    F: std::future::Future<Output = Result<T>> + Send + 'static,
    T: Send + 'static,
{
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .context("failed to create tokio runtime for inventory fetch")?;
            rt.block_on(fut)
        })
        .join()
        .map_err(|_| anyhow!("inventory fetch worker thread panicked"))?
    } else {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .context("failed to create tokio runtime for inventory fetch")?;
        rt.block_on(fut)
    }
}

pub(crate) fn build_http_client(insecure_tls: bool) -> Result<reqwest::Client> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .timeout(HTTP_TIMEOUT)
        .danger_accept_invalid_certs(insecure_tls)
        .build()
        .context("failed to build Proxmox HTTP client")
}

pub(crate) async fn authenticate(
    client: &reqwest::Client,
    cfg: &ProxmoxConfig,
) -> Result<ProxmoxAuth> {
    if let (Some(id), Some(secret)) = (&cfg.token_id, &cfg.token_secret) {
        return Ok(ProxmoxAuth::ApiToken {
            header_value: format!("PVEAPIToken={id}={secret}"),
        });
    }

    let username = cfg
        .username
        .as_deref()
        .ok_or_else(|| anyhow!("missing Proxmox username for ticket authentication"))?;
    let password = cfg
        .password
        .as_deref()
        .ok_or_else(|| anyhow!("missing Proxmox password for ticket authentication"))?;

    let url = format!("{}/api2/json/access/ticket", cfg.base_url());
    let resp = client
        .post(&url)
        .json(&serde_json::json!({
            "username": username,
            "password": password,
        }))
        .send()
        .await
        .with_context(|| format!("Proxmox ticket request failed for {}", cfg.base_url()))?;

    let status = resp.status();
    if !status.is_success() {
        bail!("Proxmox authentication failed with HTTP {status}");
    }

    let body: Value = resp
        .json()
        .await
        .context("invalid JSON in Proxmox ticket response")?;
    let ticket = body
        .pointer("/data/ticket")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("Proxmox ticket response missing data.ticket"))?;
    let csrf_token = body
        .pointer("/data/CSRFPreventionToken")
        .and_then(Value::as_str)
        .unwrap_or_default();

    Ok(ProxmoxAuth::Ticket {
        ticket: ticket.to_string(),
        csrf_token: csrf_token.to_string(),
    })
}

async fn fetch_async(cfg: &ProxmoxConfig) -> Result<Vec<DiscoveredHost>> {
    let client = build_http_client(cfg.insecure_tls)?;
    let auth = authenticate(&client, cfg).await?;

    let url = format!("{}/api2/json/cluster/resources?type=vm", cfg.base_url());
    let resp = auth
        .apply(client.get(&url))
        .send()
        .await
        .context("failed to query Proxmox cluster resources")?;

    let status = resp.status();
    if !status.is_success() {
        bail!("Proxmox cluster resources request failed with HTTP {status}");
    }

    let body: Value = resp
        .json()
        .await
        .context("invalid JSON from Proxmox cluster resources")?;
    let resources = parse_cluster_resources(&body, cfg.node_filter.as_deref(), cfg.include_stopped);

    let mut hosts = Vec::with_capacity(resources.len());
    for vm in resources {
        let discovered_ip = if vm.status == "running" {
            discover_guest_ip(&client, &auth, cfg.base_url(), &vm).await
        } else {
            None
        };

        let host =
            discovered_ip.unwrap_or_else(|| format!("pve://{}/{}/{}", vm.node, vm.kind, vm.vmid));

        let mut tags = vec![
            "proxmox".to_string(),
            vm.kind.as_str().to_string(),
            format!("node:{}", vm.node),
            format!("status:{}", vm.status),
        ];
        tags.extend(vm.tags);

        hosts.push(DiscoveredHost {
            external_id: format!("{}:{}:{}", vm.node, vm.kind, vm.vmid),
            name: vm.name,
            host,
            user: cfg.default_user.clone(),
            tags,
            ..Default::default()
        });
    }

    Ok(hosts)
}

async fn discover_guest_ip(
    client: &reqwest::Client,
    auth: &ProxmoxAuth,
    base_url: &str,
    vm: &ClusterVmResource,
) -> Option<String> {
    match vm.kind {
        PveGuestKind::Lxc => {
            let url = format!(
                "{base_url}/api2/json/nodes/{}/lxc/{}/interfaces",
                vm.node, vm.vmid
            );
            let resp = auth.apply(client.get(&url)).send().await.ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let body: Value = resp.json().await.ok()?;
            parse_lxc_interfaces(&body)
        }
        PveGuestKind::Qemu => {
            let url = format!(
                "{base_url}/api2/json/nodes/{}/qemu/{}/agent",
                vm.node, vm.vmid
            );
            let resp = auth
                .apply(client.post(&url))
                .json(&serde_json::json!({ "command": "network-get-interfaces" }))
                .send()
                .await
                .ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let body: Value = resp.json().await.ok()?;
            parse_qemu_agent_interfaces(&body)
        }
    }
}

/// Execute a power or snapshot action on a Proxmox guest and return its UPID task identifier.
pub async fn execute_action(
    cfg: &ProxmoxConfig,
    node: &str,
    kind: PveGuestKind,
    vmid: u32,
    action: ProxmoxAction,
) -> Result<String> {
    let client = build_http_client(cfg.insecure_tls)?;
    let auth = authenticate(&client, cfg).await?;

    let (url, payload) = match action {
        ProxmoxAction::Start => (
            format!(
                "{}/api2/json/nodes/{node}/{kind}/{vmid}/status/start",
                cfg.base_url()
            ),
            serde_json::json!({}),
        ),
        ProxmoxAction::Shutdown => (
            format!(
                "{}/api2/json/nodes/{node}/{kind}/{vmid}/status/shutdown",
                cfg.base_url()
            ),
            serde_json::json!({}),
        ),
        ProxmoxAction::Reboot => (
            format!(
                "{}/api2/json/nodes/{node}/{kind}/{vmid}/status/reboot",
                cfg.base_url()
            ),
            serde_json::json!({}),
        ),
        ProxmoxAction::Snapshot { name, description } => {
            let mut body = serde_json::json!({ "snapname": name });
            if let Some(desc) = description
                && let Some(obj) = body.as_object_mut()
            {
                obj.insert("description".to_string(), Value::String(desc));
            }
            (
                format!(
                    "{}/api2/json/nodes/{node}/{kind}/{vmid}/snapshot",
                    cfg.base_url()
                ),
                body,
            )
        }
    };

    let mut req = auth.apply(client.post(&url));
    if !payload.as_object().is_some_and(serde_json::Map::is_empty)
        || auth.is_mutating_requires_csrf()
    {
        req = req.json(&payload);
    }

    let resp = req
        .send()
        .await
        .with_context(|| format!("Proxmox action request failed for {node}/{kind}/{vmid}"))?;
    let status = resp.status();
    if !status.is_success() {
        bail!("Proxmox action failed with HTTP {status}");
    }

    let body: Value = resp
        .json()
        .await
        .context("invalid JSON in Proxmox action response")?;
    body.get("data")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("Proxmox action response missing UPID in 'data'"))
}

/// Parse `/api2/json/cluster/resources?type=vm` JSON into filtered guest records.
pub fn parse_cluster_resources(
    value: &Value,
    node_filter: Option<&str>,
    include_stopped: bool,
) -> Vec<ClusterVmResource> {
    let Some(items) = value.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };

    let filter = node_filter
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    let mut out = Vec::new();
    for item in items {
        let Some(kind_str) = item.get("type").and_then(Value::as_str) else {
            continue;
        };
        let Some(kind) = PveGuestKind::parse(kind_str) else {
            continue;
        };
        let template = item
            .get("template")
            .and_then(|v| v.as_u64().or_else(|| v.as_bool().map(u64::from)))
            .unwrap_or(0)
            != 0;
        if template {
            continue;
        }
        let Some(node) = item
            .get("node")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if let Some(ref f) = filter
            && node.to_ascii_lowercase() != *f
        {
            continue;
        }
        let Some(vmid) = item
            .get("vmid")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
        else {
            continue;
        };
        let status = item
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        if !include_stopped && status != "running" {
            continue;
        }
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{kind}-{vmid}"));
        let tags = item
            .get("tags")
            .and_then(Value::as_str)
            .map(|raw| {
                raw.split([';', ',', ' '])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();

        out.push(ClusterVmResource {
            node: node.to_string(),
            kind,
            vmid,
            name,
            status,
            tags,
            template,
        });
    }

    out
}

/// Extract the best non-loopback IP from `/api2/json/nodes/{node}/lxc/{vmid}/interfaces`.
/// Prefers IPv4 over IPv6 and strips CIDR suffixes.
pub fn parse_lxc_interfaces(value: &Value) -> Option<String> {
    let items = value.get("data").and_then(Value::as_array)?;
    let mut ipv6_fallback: Option<String> = None;

    for iface in items {
        let name = iface
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if name == "lo" {
            continue;
        }
        if let Some(ip4) = iface.get("inet").and_then(Value::as_str)
            && let Some(clean) = normalize_ip(ip4)
            && is_usable_ipv4(&clean)
        {
            return Some(clean);
        }
        if ipv6_fallback.is_none()
            && let Some(ip6) = iface.get("inet6").and_then(Value::as_str)
            && let Some(clean) = normalize_ip(ip6)
            && is_usable_ipv6(&clean)
        {
            ipv6_fallback = Some(clean);
        }
    }

    ipv6_fallback
}

/// Extract the best non-loopback IP from QEMU Guest Agent `network-get-interfaces` output.
/// Prefers IPv4 over IPv6.
pub fn parse_qemu_agent_interfaces(value: &Value) -> Option<String> {
    let result = value
        .pointer("/data/result")
        .or_else(|| value.get("result"))
        .and_then(Value::as_array)?;

    let mut ipv6_fallback: Option<String> = None;

    for iface in result {
        let name = iface
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if name == "lo" || name.starts_with("Loopback") {
            continue;
        }
        let Some(addrs) = iface.get("ip-addresses").and_then(Value::as_array) else {
            continue;
        };
        for addr in addrs {
            let ip_type = addr
                .get("ip-address-type")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let Some(raw) = addr.get("ip-address").and_then(Value::as_str) else {
                continue;
            };
            let Some(clean) = normalize_ip(raw) else {
                continue;
            };
            match ip_type {
                "ipv4" if is_usable_ipv4(&clean) => return Some(clean),
                "ipv6" if ipv6_fallback.is_none() && is_usable_ipv6(&clean) => {
                    ipv6_fallback = Some(clean);
                }
                _ => {}
            }
        }
    }

    ipv6_fallback
}

fn normalize_ip(raw: &str) -> Option<String> {
    let stripped = raw.trim().split('/').next()?.trim();
    if stripped.is_empty() {
        None
    } else {
        Some(stripped.to_string())
    }
}

fn is_usable_ipv4(ip: &str) -> bool {
    ip.parse::<std::net::Ipv4Addr>()
        .is_ok_and(|addr| !addr.is_loopback() && !addr.is_link_local() && !addr.is_unspecified())
}

fn is_usable_ipv6(ip: &str) -> bool {
    ip.parse::<std::net::Ipv6Addr>().is_ok_and(|addr| {
        !addr.is_loopback()
            && !addr.is_unspecified()
            && !ip.to_ascii_lowercase().starts_with("fe80:")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::SourceKind;

    #[test]
    fn parses_cluster_resources_with_filters_and_tags() {
        let json = serde_json::json!({
            "data": [
                {
                    "type": "qemu",
                    "node": "pve01",
                    "vmid": 100,
                    "name": "web-01",
                    "status": "running",
                    "tags": "prod;frontend,linux"
                },
                {
                    "type": "lxc",
                    "node": "pve01",
                    "vmid": 104,
                    "name": "db-01",
                    "status": "stopped",
                    "tags": "db"
                },
                {
                    "type": "qemu",
                    "node": "pve02",
                    "vmid": 200,
                    "name": "worker-01",
                    "status": "running"
                },
                {
                    "type": "qemu",
                    "node": "pve01",
                    "vmid": 9000,
                    "name": "ubuntu-template",
                    "status": "stopped",
                    "template": 1
                },
                {
                    "type": "storage",
                    "node": "pve01",
                    "status": "available"
                }
            ]
        });

        let running_pve01 = parse_cluster_resources(&json, Some("pve01"), false);
        assert_eq!(running_pve01.len(), 1);
        assert_eq!(running_pve01[0].vmid, 100);
        assert_eq!(running_pve01[0].kind, PveGuestKind::Qemu);
        assert_eq!(running_pve01[0].tags, vec!["prod", "frontend", "linux"]);

        let all_nodes_incl_stopped = parse_cluster_resources(&json, None, true);
        assert_eq!(all_nodes_incl_stopped.len(), 3);
        assert_eq!(all_nodes_incl_stopped[1].kind, PveGuestKind::Lxc);
        assert_eq!(all_nodes_incl_stopped[2].node, "pve02");
    }

    #[test]
    fn parses_lxc_interfaces_prefers_ipv4_and_falls_back_to_ipv6() {
        let with_v4 = serde_json::json!({
            "data": [
                { "name": "lo", "inet": "127.0.0.1/8", "inet6": "::1/128" },
                { "name": "eth0", "inet": "10.0.10.42/24", "inet6": "fe80::1/64" }
            ]
        });
        assert_eq!(
            parse_lxc_interfaces(&with_v4).as_deref(),
            Some("10.0.10.42")
        );

        let only_v6 = serde_json::json!({
            "data": [
                { "name": "lo", "inet": "127.0.0.1/8", "inet6": "::1/128" },
                { "name": "eth0", "inet6": "2001:db8::42/64" }
            ]
        });
        assert_eq!(
            parse_lxc_interfaces(&only_v6).as_deref(),
            Some("2001:db8::42")
        );

        let only_link_local = serde_json::json!({
            "data": [
                { "name": "eth0", "inet": "169.254.1.2/16", "inet6": "fe80::1/64" }
            ]
        });
        assert_eq!(parse_lxc_interfaces(&only_link_local), None);
    }

    #[test]
    fn parses_qemu_agent_interfaces_skips_loopback() {
        let json = serde_json::json!({
            "data": {
                "result": [
                    {
                        "name": "lo",
                        "ip-addresses": [
                            { "ip-address-type": "ipv4", "ip-address": "127.0.0.1" },
                            { "ip-address-type": "ipv6", "ip-address": "::1" }
                        ]
                    },
                    {
                        "name": "ens18",
                        "ip-addresses": [
                            { "ip-address-type": "ipv6", "ip-address": "fe80::abcd" },
                            { "ip-address-type": "ipv6", "ip-address": "2001:db8::99" },
                            { "ip-address-type": "ipv4", "ip-address": "192.168.1.55" }
                        ]
                    }
                ]
            }
        });
        assert_eq!(
            parse_qemu_agent_interfaces(&json).as_deref(),
            Some("192.168.1.55")
        );
    }

    #[test]
    fn proxmox_config_redacts_secrets_in_debug() {
        let cfg = ProxmoxConfig {
            endpoint: "https://pve01.local:8006".to_string(),
            token_id: Some("root@pam!bssh".to_string()),
            token_secret: Some("super-secret-token".to_string()),
            username: Some("root@pam".to_string()),
            password: Some("super-secret-pass".to_string()),
            node_filter: None,
            include_stopped: false,
            insecure_tls: true,
            default_user: Some("root".to_string()),
        };
        let rendered = format!("{cfg:?}");
        assert!(!rendered.contains("super-secret-token"));
        assert!(!rendered.contains("super-secret-pass"));
        assert!(rendered.contains("[REDACTED]"));
    }

    #[test]
    fn proxmox_config_from_source_validates_auth() {
        let src = Source::new(
            "home-pve".to_string(),
            SourceKind::SshConfig,
            serde_json::json!({
                "endpoint": "https://pve01.local:8006/"
            }),
        );
        assert!(ProxmoxConfig::from_source(&src).is_err());

        let valid = Source::new(
            "home-pve".to_string(),
            SourceKind::SshConfig,
            serde_json::json!({
                "endpoint": "https://pve01.local:8006/",
                "token_id": "root@pam!bssh",
                "token_secret": "abc123",
                "include_stopped": true
            }),
        );
        let parsed = ProxmoxConfig::from_source(&valid).expect("valid config");
        assert_eq!(parsed.base_url(), "https://pve01.local:8006");
        assert!(parsed.include_stopped);
    }
}
