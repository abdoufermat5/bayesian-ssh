use super::parse::{parse_guest_ip_candidates, parse_vcenter_hosts, parse_vcenter_vms};
use super::{
    GUEST_IP_CONCURRENCY, HTTP_TIMEOUT, SESSION_HEADER, TLS_PROBE_TIMEOUT, VcenterHost, VcenterVm,
    VmwareConfig,
};
use crate::models::{DiscoveredHost, ProviderMeta};
use crate::services::inventory::discover::SourceTestResult;
use crate::services::inventory::ip_filter;
use crate::services::inventory::tls::{self, TlsPolicy};
use anyhow::{Context, Result, anyhow, bail};
use futures_util::stream::{self, StreamExt};
use serde_json::Value;
use std::collections::HashMap;
use tracing::warn;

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

pub(super) fn extract_session_token(raw: &str) -> Result<String> {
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

pub(super) async fn test_connection_async(cfg: &VmwareConfig) -> Result<SourceTestResult> {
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

pub(super) async fn fetch_async(cfg: &VmwareConfig) -> Result<Vec<DiscoveredHost>> {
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

pub(super) fn esxi_to_discovered_host(
    esxi: VcenterHost,
    default_user: Option<&str>,
) -> DiscoveredHost {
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

pub(super) fn vm_to_discovered_host(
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
