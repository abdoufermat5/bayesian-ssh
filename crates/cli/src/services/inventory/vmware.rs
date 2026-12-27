//! VMware vSphere / vCenter REST API inventory provider and power actions.
//!
//! Authenticates via `POST /api/session` (vSphere 7.0 U2+/8.0) with automatic
//! fallback to the legacy `POST /rest/com/vmware/cis/session` endpoint.
//! Discovers guest IPs via VMware Tools; falls back to `vsphere://<host>/<vm>`
//! so out-of-band serial/WebMKS rescue consoles remain reachable.

use super::proxmox::block_on_sync;
use super::{InventoryProvider, config_bool, config_str};
use crate::models::{DiscoveredHost, Source};
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use std::time::Duration;

const HTTP_TIMEOUT: Duration = Duration::from_secs(20);
pub const SESSION_HEADER: &str = "vmware-api-session-id";

/// Power actions supported by the vCenter VM Power REST API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VmwarePowerAction {
    Start,
    Stop,
    Reset,
    Suspend,
}

impl VmwarePowerAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Reset => "reset",
            Self::Suspend => "suspend",
        }
    }
}

/// Connection configuration for a VMware vCenter REST endpoint.
///
/// `password` is redacted in `Debug` output.
#[derive(Clone, Serialize, Deserialize)]
pub struct VmwareConfig {
    pub endpoint: String,
    pub username: String,
    pub password: String,
    pub insecure_tls: bool,
    pub include_powered_off: bool,
    pub default_user: Option<String>,
}

impl fmt::Debug for VmwareConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VmwareConfig")
            .field("endpoint", &self.endpoint)
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .field("insecure_tls", &self.insecure_tls)
            .field("include_powered_off", &self.include_powered_off)
            .field("default_user", &self.default_user)
            .finish()
    }
}

impl VmwareConfig {
    pub fn from_source(source: &Source) -> Result<Self> {
        let endpoint = config_str(&source.config, "endpoint")
            .ok_or_else(|| anyhow!("vmware source '{}' is missing 'endpoint'", source.name))?;
        let username = config_str(&source.config, "username")
            .ok_or_else(|| anyhow!("vmware source '{}' is missing 'username'", source.name))?;
        let password = config_str(&source.config, "password")
            .ok_or_else(|| anyhow!("vmware source '{}' is missing 'password'", source.name))?;

        Ok(Self {
            endpoint: endpoint.trim_end_matches('/').to_string(),
            username,
            password,
            insecure_tls: config_bool(&source.config, "insecure_tls"),
            include_powered_off: config_bool(&source.config, "include_powered_off"),
            default_user: config_str(&source.config, "default_user")
                .or_else(|| config_str(&source.config, "user")),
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
}

pub(crate) fn build_http_client(insecure_tls: bool) -> Result<reqwest::Client> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .timeout(HTTP_TIMEOUT)
        .danger_accept_invalid_certs(insecure_tls)
        .build()
        .context("failed to build VMware HTTP client")
}

/// Authenticate against vCenter, falling back to legacy `/rest/com/vmware/cis/session`.
pub(crate) async fn create_session(client: &reqwest::Client, cfg: &VmwareConfig) -> Result<String> {
    let modern_url = format!("{}/api/session", cfg.base_url());
    let resp = client
        .post(&modern_url)
        .basic_auth(&cfg.username, Some(&cfg.password))
        .send()
        .await
        .with_context(|| format!("vCenter session request failed for {}", cfg.base_url()))?;

    if resp.status().is_success() {
        let raw = resp
            .text()
            .await
            .context("failed to read vCenter session response")?;
        return extract_session_token(&raw);
    }

    let modern_status = resp.status();
    if modern_status == reqwest::StatusCode::NOT_FOUND
        || modern_status == reqwest::StatusCode::METHOD_NOT_ALLOWED
    {
        let legacy_url = format!("{}/rest/com/vmware/cis/session", cfg.base_url());
        let legacy_resp = client
            .post(&legacy_url)
            .basic_auth(&cfg.username, Some(&cfg.password))
            .send()
            .await
            .context("legacy vCenter session request failed")?;
        let legacy_status = legacy_resp.status();
        if !legacy_status.is_success() {
            bail!("legacy vCenter authentication failed with HTTP {legacy_status}");
        }
        let body: Value = legacy_resp
            .json()
            .await
            .context("invalid JSON in legacy vCenter session response")?;
        return body
            .get("value")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| anyhow!("legacy vCenter session response missing 'value'"));
    }

    bail!("vCenter authentication failed with HTTP {modern_status}");
}

fn extract_session_token(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if let Ok(token) = serde_json::from_str::<String>(trimmed)
        && !token.is_empty()
    {
        return Ok(token);
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed)
        && let Some(token) = val.get("value").and_then(Value::as_str)
        && !token.is_empty()
    {
        return Ok(token.to_string());
    }
    if !trimmed.is_empty() && !trimmed.starts_with('{') {
        return Ok(trimmed.trim_matches('"').to_string());
    }
    bail!("unexpected vCenter session token payload")
}

async fn fetch_async(cfg: &VmwareConfig) -> Result<Vec<DiscoveredHost>> {
    let client = build_http_client(cfg.insecure_tls)?;
    let session = create_session(&client, cfg).await?;
    let endpoint_host = cfg.endpoint_host();

    let list_url = format!("{}/api/vcenter/vm", cfg.base_url());
    let resp = client
        .get(&list_url)
        .header(SESSION_HEADER, &session)
        .send()
        .await
        .context("failed to list vCenter VMs")?;
    let status = resp.status();
    if !status.is_success() {
        bail!("vCenter VM list request failed with HTTP {status}");
    }

    let body: Value = resp
        .json()
        .await
        .context("invalid JSON from vCenter VM list")?;
    let vms = parse_vcenter_vms(&body, cfg.include_powered_off);

    let mut hosts = Vec::with_capacity(vms.len());
    for vm in vms {
        let discovered_ip = if vm.power_state == "POWERED_ON" {
            discover_guest_ip(&client, &session, cfg.base_url(), &vm.vm).await
        } else {
            None
        };
        let host = discovered_ip.unwrap_or_else(|| format!("vsphere://{endpoint_host}/{}", vm.vm));

        let mut tags = vec![
            "vmware".to_string(),
            format!("power:{}", vm.power_state.to_ascii_lowercase()),
        ];
        if let Some(cpus) = vm.cpu_count {
            tags.push(format!("cpu:{cpus}"));
        }
        if let Some(mem) = vm.memory_size_mib {
            tags.push(format!("mem:{mem}MiB"));
        }

        hosts.push(DiscoveredHost {
            external_id: vm.vm,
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
    session: &str,
    base_url: &str,
    vm_id: &str,
) -> Option<String> {
    let url = format!("{base_url}/api/vcenter/vm/{vm_id}/guest/networking/interfaces");
    let resp = client
        .get(&url)
        .header(SESSION_HEADER, session)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    parse_guest_interfaces(&body)
}

/// Execute a vCenter VM power action (`start`, `stop`, `reset`, `suspend`).
pub async fn execute_power_action(
    cfg: &VmwareConfig,
    vm_id: &str,
    action: VmwarePowerAction,
) -> Result<()> {
    let client = build_http_client(cfg.insecure_tls)?;
    let session = create_session(&client, cfg).await?;

    let url = format!(
        "{}/api/vcenter/vm/{vm_id}/power?action={}",
        cfg.base_url(),
        action.as_str()
    );
    let resp = client
        .post(&url)
        .header(SESSION_HEADER, &session)
        .send()
        .await
        .with_context(|| {
            format!(
                "vCenter power action '{}' failed for {vm_id}",
                action.as_str()
            )
        })?;
    let status = resp.status();
    if !status.is_success() {
        bail!(
            "vCenter power action '{}' failed with HTTP {status}",
            action.as_str()
        );
    }
    Ok(())
}

/// Parse `GET /api/vcenter/vm` (supports both bare array and legacy `{"value": [...]}`).
pub fn parse_vcenter_vms(value: &Value, include_powered_off: bool) -> Vec<VcenterVm> {
    let items = value
        .as_array()
        .or_else(|| value.get("value").and_then(Value::as_array));
    let Some(items) = items else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for item in items {
        let Some(vm) = item
            .get("vm")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let power_state = item
            .get("power_state")
            .and_then(Value::as_str)
            .unwrap_or("UNKNOWN")
            .to_string();
        if !include_powered_off && power_state != "POWERED_ON" {
            continue;
        }
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| vm.to_string());

        out.push(VcenterVm {
            vm: vm.to_string(),
            name,
            power_state,
            cpu_count: item.get("cpu_count").and_then(Value::as_u64),
            memory_size_mib: item.get("memory_size_MiB").and_then(Value::as_u64),
        });
    }

    out
}

/// Extract the first non-loopback IPv4 (falling back to IPv6) from
/// `GET /api/vcenter/vm/{vm}/guest/networking/interfaces`.
pub fn parse_guest_interfaces(value: &Value) -> Option<String> {
    let items = value
        .as_array()
        .or_else(|| value.get("value").and_then(Value::as_array))?;

    let mut ipv6_fallback: Option<String> = None;

    for iface in items {
        let Some(addresses) = iface.pointer("/ip/ip_addresses").and_then(Value::as_array) else {
            continue;
        };
        for entry in addresses {
            let Some(raw) = entry.get("ip_address").and_then(Value::as_str) else {
                continue;
            };
            let ip = raw.trim();
            if let Ok(v4) = ip.parse::<std::net::Ipv4Addr>()
                && !v4.is_loopback()
                && !v4.is_link_local()
                && !v4.is_unspecified()
            {
                return Some(ip.to_string());
            }
            if ipv6_fallback.is_none()
                && let Ok(v6) = ip.parse::<std::net::Ipv6Addr>()
                && !v6.is_loopback()
                && !v6.is_unspecified()
                && !ip.to_ascii_lowercase().starts_with("fe80:")
            {
                ipv6_fallback = Some(ip.to_string());
            }
        }
    }

    ipv6_fallback
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vcenter_vms_array_and_legacy_envelope() {
        let modern = serde_json::json!([
            {
                "vm": "vm-42",
                "name": "app-01",
                "power_state": "POWERED_ON",
                "cpu_count": 4,
                "memory_size_MiB": 8192
            },
            {
                "vm": "vm-43",
                "name": "db-cold",
                "power_state": "POWERED_OFF",
                "cpu_count": 2,
                "memory_size_MiB": 4096
            }
        ]);

        let on_only = parse_vcenter_vms(&modern, false);
        assert_eq!(on_only.len(), 1);
        assert_eq!(on_only[0].vm, "vm-42");
        assert_eq!(on_only[0].cpu_count, Some(4));
        assert_eq!(on_only[0].memory_size_mib, Some(8192));

        let legacy = serde_json::json!({ "value": modern });
        let all = parse_vcenter_vms(&legacy, true);
        assert_eq!(all.len(), 2);
        assert_eq!(all[1].power_state, "POWERED_OFF");
    }

    #[test]
    fn parses_guest_interfaces_prefers_ipv4() {
        let json = serde_json::json!([
            {
                "nic": "4000",
                "ip": {
                    "ip_addresses": [
                        { "ip_address": "127.0.0.1" },
                        { "ip_address": "fe80::1" },
                        { "ip_address": "2001:db8::10" },
                        { "ip_address": "10.20.30.40" }
                    ]
                }
            }
        ]);
        assert_eq!(
            parse_guest_interfaces(&json).as_deref(),
            Some("10.20.30.40")
        );
    }

    #[test]
    fn parses_guest_interfaces_legacy_and_ipv6_fallback() {
        let json = serde_json::json!({
            "value": [
                {
                    "ip": {
                        "ip_addresses": [
                            { "ip_address": "169.254.0.5" },
                            { "ip_address": "::1" },
                            { "ip_address": "2001:db8::77" }
                        ]
                    }
                }
            ]
        });
        assert_eq!(
            parse_guest_interfaces(&json).as_deref(),
            Some("2001:db8::77")
        );
    }

    #[test]
    fn vmware_config_redacts_password() {
        let cfg = VmwareConfig {
            endpoint: "https://vc01.local:443/".to_string(),
            username: "administrator@vsphere.local".to_string(),
            password: "very-secret-password".to_string(),
            insecure_tls: true,
            include_powered_off: false,
            default_user: None,
        };
        let rendered = format!("{cfg:?}");
        assert!(!rendered.contains("very-secret-password"));
        assert!(rendered.contains("[REDACTED]"));
        assert_eq!(cfg.endpoint_host(), "vc01.local");
    }

    #[test]
    fn extracts_session_token_variants() {
        assert_eq!(extract_session_token("\"abc-123\"").unwrap(), "abc-123");
        assert_eq!(
            extract_session_token(r#"{"value":"legacy-456"}"#).unwrap(),
            "legacy-456"
        );
        assert!(extract_session_token("{}").is_err());
    }
}
