//! VMware vSphere / vCenter REST API inventory provider.
//!
//! Authenticates via `POST /api/session` (vSphere 7.0 U2+/8.0) with automatic
//! fallback to the legacy `POST /rest/com/vmware/cis/session` endpoint.
//! Discovers ESXi host nodes (best-effort) and virtual machines with parallel
//! guest IP lookup filtered via [`super::ip_filter`]. Falls back to
//! `vsphere://<host>/<vm>` so out-of-band serial/WebMKS rescue consoles remain
//! reachable even when VMware Tools is absent.

use super::discover::SourceTestResult;
use super::ip_filter::{self, IpCandidate};
use super::proxmox::block_on_sync;
use super::secrets::SourceSecretStore;
use super::tls::{self, TlsPolicy};
use super::{InventoryProvider, config_bool, config_str};
use crate::models::{DiscoveredHost, ProviderMeta, Source};
use anyhow::{Context, Result, anyhow, bail};
use futures_util::stream::{self, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fmt;
use std::net::IpAddr;
use std::time::Duration;
use tracing::warn;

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

/// Compatibility helper used by `vmware_console.rs`.
pub(crate) fn build_http_client(insecure_tls: bool) -> Result<reqwest::Client> {
    let policy = if insecure_tls {
        TlsPolicy::Insecure
    } else {
        TlsPolicy::Verify
    };
    tls::build_http_client(&policy, HTTP_TIMEOUT)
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

async fn test_connection_async(cfg: &VmwareConfig) -> Result<SourceTestResult> {
    let client = tls::build_http_client(&cfg.tls_policy, HTTP_TIMEOUT)?;
    let session = match create_session(&client, cfg).await {
        Ok(session) => session,
        Err(err) if is_tls_error(&err) => {
            let fingerprint = tls::probe_server_cert_fingerprint(&cfg.endpoint, TLS_PROBE_TIMEOUT)
                .await
                .ok()
                .map(|hex| TlsPolicy::format_fingerprint(&hex));
            return Ok(SourceTestResult {
                ok: false,
                summary: format!("TLS verification failed: {err}"),
                untrusted_cert_fingerprint: fingerprint,
                ..Default::default()
            });
        }
        Err(err) => return Err(err),
    };

    let vms = list_vms(&client, &session, cfg).await?;
    let mut warnings = Vec::new();
    let esxi_hosts = match list_esxi_hosts(&client, &session, cfg.base_url()).await {
        Ok(hosts) => hosts,
        Err(err) => {
            warnings.push(format!("Could not list ESXi hosts: {err}"));
            Vec::new()
        }
    };

    let node_count = esxi_hosts.len();
    let guest_count = vms.len();
    let host_count = node_count + guest_count;
    Ok(SourceTestResult {
        ok: true,
        summary: format!("Connected ({node_count} ESXi host(s), {guest_count} VM(s))"),
        cluster_name: Some(cfg.endpoint_host()),
        host_count,
        node_count,
        guest_count,
        untrusted_cert_fingerprint: None,
        warnings,
    })
}

async fn fetch_async(cfg: &VmwareConfig) -> Result<Vec<DiscoveredHost>> {
    let client = tls::build_http_client(&cfg.tls_policy, HTTP_TIMEOUT)?;
    let session = create_session(&client, cfg).await?;
    let endpoint_host = cfg.endpoint_host();

    let esxi_hosts = match list_esxi_hosts(&client, &session, cfg.base_url()).await {
        Ok(hosts) => hosts,
        Err(err) => {
            warn!("vCenter ESXi host discovery skipped (best-effort): {err}");
            Vec::new()
        }
    };

    let vms = list_vms(&client, &session, cfg).await?;
    let powered_on_ids: Vec<String> = vms
        .iter()
        .filter(|vm| vm.power_state == "POWERED_ON")
        .map(|vm| vm.vm.clone())
        .collect();

    let guest_ips: HashMap<String, String> = stream::iter(powered_on_ids)
        .map(|vm_id| {
            let client = client.clone();
            let session = session.clone();
            let base_url = cfg.base_url().to_string();
            let pref_cidr = cfg.preferred_cidr.clone();
            let pref_iface = cfg.preferred_interface.clone();
            async move {
                let ip = discover_guest_ip(
                    &client,
                    &session,
                    &base_url,
                    &vm_id,
                    pref_cidr.as_deref(),
                    pref_iface.as_deref(),
                )
                .await;
                ip.map(|addr| (vm_id, addr))
            }
        })
        .buffer_unordered(GUEST_IP_CONCURRENCY)
        .filter_map(|item| async move { item })
        .collect()
        .await;

    let mut hosts = Vec::with_capacity(esxi_hosts.len() + vms.len());
    for esxi in esxi_hosts {
        hosts.push(esxi_to_discovered_host(esxi, cfg.default_user.as_deref()));
    }
    for vm in vms {
        let discovered_ip = guest_ips.get(&vm.vm).map(String::as_str);
        hosts.push(vm_to_discovered_host(
            vm,
            &endpoint_host,
            discovered_ip,
            cfg,
        ));
    }

    Ok(hosts)
}

async fn list_esxi_hosts(
    client: &reqwest::Client,
    session: &str,
    base_url: &str,
) -> Result<Vec<VcenterHost>> {
    let url = format!("{base_url}/api/vcenter/host");
    let resp = client
        .get(&url)
        .header(SESSION_HEADER, session)
        .send()
        .await
        .context("failed to list vCenter ESXi hosts")?;
    let status = resp.status();
    if !status.is_success() {
        bail!("vCenter ESXi host list request failed with HTTP {status}");
    }
    let body: Value = resp
        .json()
        .await
        .context("invalid JSON from vCenter ESXi host list")?;
    Ok(parse_vcenter_hosts(&body))
}

async fn list_vms(
    client: &reqwest::Client,
    session: &str,
    cfg: &VmwareConfig,
) -> Result<Vec<VcenterVm>> {
    let list_url = format!("{}/api/vcenter/vm", cfg.base_url());
    let resp = client
        .get(&list_url)
        .header(SESSION_HEADER, session)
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
    Ok(parse_vcenter_vms(&body, cfg.include_powered_off))
}

async fn discover_guest_ip(
    client: &reqwest::Client,
    session: &str,
    base_url: &str,
    vm_id: &str,
    preferred_cidr: Option<&str>,
    preferred_iface: Option<&str>,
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
    let candidates = parse_guest_ip_candidates(&body);
    ip_filter::select_best_ip(&candidates, preferred_cidr, preferred_iface)
}

fn esxi_to_discovered_host(esxi: VcenterHost, default_user: Option<&str>) -> DiscoveredHost {
    let status = esxi
        .connection_state
        .as_deref()
        .or(esxi.power_state.as_deref())
        .map(str::to_ascii_lowercase);
    let mut tags = vec!["vmware".to_string(), "esxi".to_string()];
    if let Some(ref st) = status {
        tags.push(format!("status:{st}"));
    }
    DiscoveredHost {
        external_id: format!("esxi:{}", esxi.host),
        name: esxi.name.clone(),
        host: esxi.name.clone(),
        user: default_user.map(str::to_owned),
        tags,
        provider_meta: Some(ProviderMeta {
            provider: Some("vmware".to_string()),
            node: Some(esxi.name.clone()),
            node_host: Some(esxi.name),
            resource_kind: Some("esxi".to_string()),
            resource_id: Some(esxi.host),
            status,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn vm_to_discovered_host(
    vm: VcenterVm,
    endpoint_host: &str,
    discovered_ip: Option<&str>,
    cfg: &VmwareConfig,
) -> DiscoveredHost {
    let console_uri = format!("vsphere://{endpoint_host}/{}", vm.vm);
    let host = discovered_ip
        .map(str::to_owned)
        .unwrap_or_else(|| console_uri.clone());
    let status = vm.power_state.to_ascii_lowercase();

    let mut tags = vec!["vmware".to_string(), format!("power:{status}")];
    if let Some(cpus) = vm.cpu_count {
        tags.push(format!("cpu:{cpus}"));
    }
    if let Some(mem) = vm.memory_size_mib {
        tags.push(format!("mem:{mem}MiB"));
    }

    DiscoveredHost {
        external_id: vm.vm.clone(),
        name: vm.name,
        host,
        user: cfg.default_user.clone(),
        tags,
        console_uri: Some(console_uri),
        provider_meta: Some(ProviderMeta {
            provider: Some("vmware".to_string()),
            resource_kind: Some("vm".to_string()),
            resource_id: Some(vm.vm),
            status: Some(status),
            cpus: vm.cpu_count.and_then(|c| u32::try_from(c).ok()),
            memory_mb: vm.memory_size_mib,
            jump_via_hypervisor: cfg.jump_via_hypervisor,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn is_tls_error(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        let msg = cause.to_string().to_ascii_lowercase();
        msg.contains("certificate")
            || msg.contains("unknown issuer")
            || msg.contains("unknownissuer")
            || msg.contains("invalid peer")
            || msg.contains("self signed")
            || msg.contains("self-signed")
            || msg.contains("bad certificate")
            || msg.contains("fingerprint mismatch")
    })
}

/// Parse `GET /api/vcenter/host` (supports bare array and legacy `{"value": [...]}`).
pub fn parse_vcenter_hosts(value: &Value) -> Vec<VcenterHost> {
    let items = value
        .as_array()
        .or_else(|| value.get("value").and_then(Value::as_array));
    let Some(items) = items else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for item in items {
        let Some(host) = item
            .get("host")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(host)
            .to_string();
        out.push(VcenterHost {
            host: host.to_string(),
            name,
            connection_state: item
                .get("connection_state")
                .and_then(Value::as_str)
                .map(str::to_owned),
            power_state: item
                .get("power_state")
                .and_then(Value::as_str)
                .map(str::to_owned),
        });
    }
    out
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

/// Parse IP candidates from `GET /api/vcenter/vm/{vm}/guest/networking/interfaces`.
pub fn parse_guest_ip_candidates(value: &Value) -> Vec<IpCandidate> {
    let Some(items) = value
        .as_array()
        .or_else(|| value.get("value").and_then(Value::as_array))
    else {
        return Vec::new();
    };

    let mut candidates = Vec::new();
    for iface in items {
        let iface_name = iface
            .get("name")
            .or_else(|| iface.get("label"))
            .or_else(|| iface.get("nic"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned);
        let Some(addresses) = iface.pointer("/ip/ip_addresses").and_then(Value::as_array) else {
            continue;
        };
        for entry in addresses {
            let Some(raw) = entry.get("ip_address").and_then(Value::as_str) else {
                continue;
            };
            let cleaned = raw.trim().split('/').next().unwrap_or(raw.trim());
            let cleaned = cleaned.split('%').next().unwrap_or(cleaned);
            if let Ok(ip) = cleaned.trim().parse::<IpAddr>() {
                candidates.push(IpCandidate {
                    ip,
                    interface: iface_name.clone(),
                });
            }
        }
    }
    candidates
}

/// Select the best SSH-reachable IP from
/// `GET /api/vcenter/vm/{vm}/guest/networking/interfaces`, filtering virtual
/// and loopback addresses via [`ip_filter::select_best_ip`].
pub fn parse_guest_interfaces(value: &Value) -> Option<String> {
    let candidates = parse_guest_ip_candidates(value);
    ip_filter::select_best_ip(&candidates, None, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::SourceKind;

    #[test]
    fn parses_vcenter_hosts_and_maps_esxi_node() {
        let json = serde_json::json!([
            {
                "host": "host-10",
                "name": "esxi-01.lab.local",
                "connection_state": "CONNECTED",
                "power_state": "POWERED_ON"
            }
        ]);
        let hosts = parse_vcenter_hosts(&json);
        assert_eq!(hosts.len(), 1);
        let discovered = esxi_to_discovered_host(hosts[0].clone(), Some("root"));
        assert_eq!(discovered.external_id, "esxi:host-10");
        assert_eq!(discovered.host, "esxi-01.lab.local");
        assert_eq!(discovered.user.as_deref(), Some("root"));
        let meta = discovered.provider_meta.expect("provider_meta");
        assert_eq!(meta.provider.as_deref(), Some("vmware"));
        assert_eq!(meta.resource_kind.as_deref(), Some("esxi"));
        assert_eq!(meta.node.as_deref(), Some("esxi-01.lab.local"));
        assert_eq!(meta.node_host.as_deref(), Some("esxi-01.lab.local"));
        assert_eq!(meta.status.as_deref(), Some("connected"));
    }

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
    fn parses_guest_interfaces_filters_virtual_and_prefers_ipv4() {
        let json = serde_json::json!([
            {
                "name": "docker0",
                "ip": { "ip_addresses": [{ "ip_address": "172.17.0.1" }] }
            },
            {
                "name": "veth1234",
                "ip": { "ip_addresses": [{ "ip_address": "10.99.0.1" }] }
            },
            {
                "name": "ens192",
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
    fn vm_to_discovered_host_sets_console_uri_and_meta() {
        let cfg = VmwareConfig {
            endpoint: "https://vc01.local/".to_string(),
            username: "admin".to_string(),
            password: "secret".to_string(),
            insecure_tls: false,
            tls_policy: TlsPolicy::Verify,
            include_powered_off: true,
            default_user: Some("ops".to_string()),
            preferred_cidr: None,
            preferred_interface: None,
            jump_via_hypervisor: true,
        };
        let vm = VcenterVm {
            vm: "vm-7".to_string(),
            name: "rescue-box".to_string(),
            power_state: "POWERED_OFF".to_string(),
            cpu_count: Some(2),
            memory_size_mib: Some(4096),
        };
        let host = vm_to_discovered_host(vm, "vc01.local", None, &cfg);
        assert_eq!(host.host, "vsphere://vc01.local/vm-7");
        assert_eq!(
            host.console_uri.as_deref(),
            Some("vsphere://vc01.local/vm-7")
        );
        let meta = host.provider_meta.expect("provider_meta");
        assert_eq!(meta.provider.as_deref(), Some("vmware"));
        assert_eq!(meta.resource_kind.as_deref(), Some("vm"));
        assert_eq!(meta.resource_id.as_deref(), Some("vm-7"));
        assert_eq!(meta.status.as_deref(), Some("powered_off"));
        assert_eq!(meta.cpus, Some(2));
        assert_eq!(meta.memory_mb, Some(4096));
        assert!(meta.jump_via_hypervisor);
    }

    #[test]
    fn vmware_config_defaults_include_powered_off_and_redacts_password() {
        let src = Source::new(
            "vc01".to_string(),
            SourceKind::Vmware,
            serde_json::json!({
                "endpoint": "https://vc01.local:443/",
                "username": "administrator@vsphere.local",
                "password": "very-secret-password",
                "preferred_cidr": "10.20.0.0/16",
                "preferred_interface": "ens192",
                "jump_via_hypervisor": true
            }),
        );
        let cfg = VmwareConfig::from_source(&src).expect("config");
        assert!(cfg.include_powered_off);
        assert!(cfg.jump_via_hypervisor);
        assert_eq!(cfg.preferred_cidr.as_deref(), Some("10.20.0.0/16"));
        assert_eq!(cfg.preferred_interface.as_deref(), Some("ens192"));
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
