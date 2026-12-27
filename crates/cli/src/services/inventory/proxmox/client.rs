//! HTTP client, multi-node failover, and cluster discovery for Proxmox VE.

use super::super::discover::SourceTestResult;
use super::super::ip_filter::{IpCandidate, parse_cloud_init_ipconfigs, select_best_ip};
use super::super::tls::{TlsPolicy, build_http_client, probe_server_cert_fingerprint};
use super::parsers::{
    ClusterNodeResource, ClusterStatusInfo, parse_cluster_nodes, parse_cluster_resources,
    parse_cluster_status, parse_lxc_interface_candidates, parse_qemu_agent_interface_candidates,
};
use super::{ClusterVmResource, ProxmoxAuth, ProxmoxConfig, PveGuestKind};
use crate::models::{DiscoveredHost, ProviderMeta};
use anyhow::{Context, Result, anyhow, bail};
use futures_util::stream::{self, StreamExt};
use serde_json::Value;
use std::collections::{HashSet, VecDeque};
use std::time::Duration;

const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
const TLS_PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const IP_DISCOVERY_CONCURRENCY: usize = 12;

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

pub(crate) async fn authenticate(
    client: &reqwest::Client,
    cfg: &ProxmoxConfig,
) -> Result<ProxmoxAuth> {
    authenticate_at(client, cfg, cfg.base_url()).await
}

pub(crate) async fn authenticate_at(
    client: &reqwest::Client,
    cfg: &ProxmoxConfig,
    base_url: &str,
) -> Result<ProxmoxAuth> {
    let base_url = base_url.trim_end_matches('/');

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

    let url = format!("{base_url}/api2/json/access/ticket");
    let resp = client
        .post(&url)
        .json(&serde_json::json!({
            "username": username,
            "password": password,
        }))
        .send()
        .await
        .with_context(|| format!("Proxmox ticket request failed for {base_url}"))?;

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

struct ClusterSnapshot {
    base_url: String,
    auth: ProxmoxAuth,
    status: ClusterStatusInfo,
    nodes: Vec<ClusterNodeResource>,
    vms: Vec<ClusterVmResource>,
}

async fn fetch_cluster_snapshot(
    client: &reqwest::Client,
    cfg: &ProxmoxConfig,
) -> std::result::Result<ClusterSnapshot, (String, anyhow::Error)> {
    let mut queue: VecDeque<String> = cfg.candidate_endpoints().into_iter().collect();
    let mut visited = HashSet::new();
    let mut first_failure: Option<(String, anyhow::Error)> = None;

    while let Some(endpoint) = queue.pop_front() {
        let endpoint = endpoint.trim_end_matches('/').to_string();
        if !visited.insert(endpoint.clone()) {
            continue;
        }

        let auth = match authenticate_at(client, cfg, &endpoint).await {
            Ok(auth) => auth,
            Err(err) => {
                if first_failure.is_none() {
                    first_failure = Some((endpoint, err));
                }
                continue;
            }
        };

        // Best-effort cluster metadata; also seeds additional failover member IPs.
        let status = match fetch_cluster_status(client, &auth, &endpoint).await {
            Ok(info) => {
                for member_ip in info.node_ips.values() {
                    let candidate = cfg.endpoint_for_host(member_ip);
                    if !visited.contains(&candidate) && !queue.iter().any(|e| e == &candidate) {
                        queue.push_back(candidate);
                    }
                }
                info
            }
            Err(_) => ClusterStatusInfo::default(),
        };

        let vms = match fetch_cluster_vms(client, &auth, &endpoint, cfg).await {
            Ok(vms) => vms,
            Err(err) => {
                if first_failure.is_none() {
                    first_failure = Some((endpoint, err));
                }
                continue;
            }
        };

        let nodes = fetch_cluster_nodes(client, &auth, &endpoint, cfg)
            .await
            .unwrap_or_default();

        return Ok(ClusterSnapshot {
            base_url: endpoint,
            auth,
            status,
            nodes,
            vms,
        });
    }

    Err(first_failure.unwrap_or_else(|| {
        (
            cfg.base_url().to_string(),
            anyhow!("no reachable Proxmox API endpoint"),
        )
    }))
}

async fn fetch_cluster_status(
    client: &reqwest::Client,
    auth: &ProxmoxAuth,
    base_url: &str,
) -> Result<ClusterStatusInfo> {
    let url = format!("{base_url}/api2/json/cluster/status");
    let resp = auth
        .apply(client.get(&url))
        .send()
        .await
        .with_context(|| format!("failed to query Proxmox cluster status on {base_url}"))?;
    if !resp.status().is_success() {
        bail!("Proxmox cluster status returned HTTP {}", resp.status());
    }
    let body: Value = resp
        .json()
        .await
        .context("invalid JSON from Proxmox cluster status")?;
    Ok(parse_cluster_status(&body))
}

async fn fetch_cluster_nodes(
    client: &reqwest::Client,
    auth: &ProxmoxAuth,
    base_url: &str,
    cfg: &ProxmoxConfig,
) -> Result<Vec<ClusterNodeResource>> {
    let primary_url = format!("{base_url}/api2/json/cluster/resources?type=node");
    if let Ok(resp) = auth.apply(client.get(&primary_url)).send().await
        && resp.status().is_success()
        && let Ok(body) = resp.json::<Value>().await
    {
        return Ok(parse_cluster_nodes(&body, cfg.node_filter.as_deref()));
    }

    let fallback_url = format!("{base_url}/api2/json/nodes");
    let resp = auth
        .apply(client.get(&fallback_url))
        .send()
        .await
        .with_context(|| format!("failed to query Proxmox nodes on {base_url}"))?;
    if !resp.status().is_success() {
        bail!("Proxmox nodes request failed with HTTP {}", resp.status());
    }
    let body: Value = resp
        .json()
        .await
        .context("invalid JSON from Proxmox nodes response")?;
    Ok(parse_cluster_nodes(&body, cfg.node_filter.as_deref()))
}

async fn fetch_cluster_vms(
    client: &reqwest::Client,
    auth: &ProxmoxAuth,
    base_url: &str,
    cfg: &ProxmoxConfig,
) -> Result<Vec<ClusterVmResource>> {
    let url = format!("{base_url}/api2/json/cluster/resources?type=vm");
    let resp = auth
        .apply(client.get(&url))
        .send()
        .await
        .with_context(|| format!("failed to query Proxmox cluster resources on {base_url}"))?;

    let status = resp.status();
    if !status.is_success() {
        bail!("Proxmox cluster resources request failed with HTTP {status}");
    }

    let body: Value = resp
        .json()
        .await
        .context("invalid JSON from Proxmox cluster resources")?;
    Ok(parse_cluster_resources(
        &body,
        cfg.node_filter.as_deref(),
        cfg.include_stopped,
    ))
}

pub(super) async fn fetch_async(cfg: &ProxmoxConfig) -> Result<Vec<DiscoveredHost>> {
    let tls_policy = cfg.effective_tls_policy();
    let client = build_http_client(&tls_policy, HTTP_TIMEOUT)?;
    let snapshot = fetch_cluster_snapshot(&client, cfg)
        .await
        .map_err(|(_, err)| err)?;

    let endpoint_host = extract_endpoint_host(&snapshot.base_url);
    let mut hosts = Vec::with_capacity(snapshot.nodes.len() + snapshot.vms.len());

    for node in &snapshot.nodes {
        hosts.push(build_node_discovered_host(
            cfg,
            node,
            &snapshot.status,
            endpoint_host.as_deref(),
        ));
    }

    let base_url = snapshot.base_url;
    let auth = snapshot.auth;
    let status = snapshot.status;
    let mut indexed_vms: Vec<(usize, DiscoveredHost)> =
        stream::iter(snapshot.vms.into_iter().enumerate())
            .map(|(idx, vm)| {
                let client = &client;
                let auth = &auth;
                let base_url = base_url.as_str();
                let status = &status;
                let endpoint_host = endpoint_host.as_deref();
                async move {
                    let discovered_ip = discover_guest_ip(client, auth, base_url, cfg, &vm).await;
                    let host =
                        build_vm_discovered_host(cfg, &vm, discovered_ip, status, endpoint_host);
                    (idx, host)
                }
            })
            .buffer_unordered(IP_DISCOVERY_CONCURRENCY)
            .collect()
            .await;

    indexed_vms.sort_by_key(|(idx, _)| *idx);
    hosts.extend(indexed_vms.into_iter().map(|(_, host)| host));

    Ok(hosts)
}

pub(super) async fn test_connection_async(cfg: &ProxmoxConfig) -> Result<SourceTestResult> {
    let tls_policy = cfg.effective_tls_policy();
    let client = build_http_client(&tls_policy, HTTP_TIMEOUT)?;

    match fetch_cluster_snapshot(&client, cfg).await {
        Ok(snapshot) => {
            let node_count = snapshot.nodes.len();
            let guest_count = snapshot.vms.len();
            let host_count = node_count + guest_count;
            let label = snapshot
                .status
                .cluster_name
                .as_deref()
                .unwrap_or(&snapshot.base_url);
            let mut warnings = Vec::new();
            if snapshot.base_url != cfg.base_url() {
                warnings.push(format!(
                    "Primary endpoint unreachable; connected via failover {}",
                    snapshot.base_url
                ));
            }
            Ok(SourceTestResult {
                ok: true,
                summary: format!(
                    "Connected to {label} ({node_count} node(s), {guest_count} guest(s))"
                ),
                cluster_name: snapshot.status.cluster_name,
                host_count,
                node_count,
                guest_count,
                untrusted_cert_fingerprint: None,
                warnings,
            })
        }
        Err((failed_endpoint, err)) => {
            if !tls_policy.is_insecure()
                && is_tls_certificate_error(&err)
                && let Ok(fp) =
                    probe_server_cert_fingerprint(&failed_endpoint, TLS_PROBE_TIMEOUT).await
            {
                return Ok(SourceTestResult {
                    ok: false,
                    summary: "Untrusted TLS certificate — pin fingerprint or trust CA".to_string(),
                    untrusted_cert_fingerprint: Some(TlsPolicy::format_fingerprint(&fp)),
                    ..Default::default()
                });
            }
            Err(err)
        }
    }
}

pub(super) fn build_node_discovered_host(
    cfg: &ProxmoxConfig,
    node: &ClusterNodeResource,
    status: &ClusterStatusInfo,
    endpoint_host: Option<&str>,
) -> DiscoveredHost {
    let node_ip = status
        .node_ips
        .get(&node.node)
        .cloned()
        .or_else(|| endpoint_host.map(str::to_owned));
    let host = node_ip.clone().unwrap_or_else(|| node.node.clone());

    let mut tags = vec![
        "proxmox".to_string(),
        "node".to_string(),
        format!("node:{}", node.node),
        format!("status:{}", node.status),
    ];
    if let Some(ref cluster) = status.cluster_name {
        tags.push(format!("cluster:{cluster}"));
    }

    DiscoveredHost {
        external_id: format!("node:{}", node.node),
        name: node.node.clone(),
        host,
        user: cfg.default_user.clone(),
        tags,
        console_uri: Some(format!("pve://{}/node", node.node)),
        provider_meta: Some(ProviderMeta {
            provider: Some("proxmox".to_string()),
            cluster: status.cluster_name.clone(),
            node: Some(node.node.clone()),
            node_host: node_ip,
            resource_kind: Some("node".to_string()),
            resource_id: Some(node.node.clone()),
            status: Some(node.status.clone()),
            pool: None,
            cpus: node.cpus,
            memory_mb: node.memory_mb,
            jump_via_hypervisor: false,
        }),
        ..Default::default()
    }
}

pub(super) fn build_vm_discovered_host(
    cfg: &ProxmoxConfig,
    vm: &ClusterVmResource,
    discovered_ip: Option<String>,
    status: &ClusterStatusInfo,
    endpoint_host: Option<&str>,
) -> DiscoveredHost {
    let console_uri = format!("pve://{}/{}/{}", vm.node, vm.kind, vm.vmid);
    let host = discovered_ip.unwrap_or_else(|| console_uri.clone());
    let node_host = status
        .node_ips
        .get(&vm.node)
        .cloned()
        .or_else(|| endpoint_host.map(str::to_owned));

    let mut tags = vec![
        "proxmox".to_string(),
        vm.kind.as_str().to_string(),
        format!("node:{}", vm.node),
        format!("status:{}", vm.status),
    ];
    if let Some(ref cluster) = status.cluster_name {
        tags.push(format!("cluster:{cluster}"));
    }
    if let Some(ref pool) = vm.pool {
        tags.push(format!("pool:{pool}"));
    }
    tags.extend(vm.tags.iter().cloned());

    DiscoveredHost {
        external_id: format!("{}:{}", vm.kind, vm.vmid),
        name: vm.name.clone(),
        host,
        user: cfg.default_user.clone(),
        tags,
        console_uri: Some(console_uri),
        provider_meta: Some(ProviderMeta {
            provider: Some("proxmox".to_string()),
            cluster: status.cluster_name.clone(),
            node: Some(vm.node.clone()),
            node_host,
            resource_kind: Some(vm.kind.as_str().to_string()),
            resource_id: Some(vm.vmid.to_string()),
            status: Some(vm.status.clone()),
            pool: vm.pool.clone(),
            cpus: vm.cpus,
            memory_mb: vm.memory_mb,
            jump_via_hypervisor: cfg.jump_via_hypervisor,
        }),
        ..Default::default()
    }
}

async fn discover_guest_ip(
    client: &reqwest::Client,
    auth: &ProxmoxAuth,
    base_url: &str,
    cfg: &ProxmoxConfig,
    vm: &ClusterVmResource,
) -> Option<String> {
    if vm.status == "running" {
        let live_candidates = fetch_live_interface_candidates(client, auth, base_url, vm).await;
        if let Some(ip) = select_best_ip(
            &live_candidates,
            cfg.preferred_cidr.as_deref(),
            cfg.preferred_interface.as_deref(),
        ) {
            return Some(ip);
        }
    }

    let ci_candidates = fetch_cloud_init_candidates(client, auth, base_url, vm).await;
    select_best_ip(
        &ci_candidates,
        cfg.preferred_cidr.as_deref(),
        cfg.preferred_interface.as_deref(),
    )
}

async fn fetch_live_interface_candidates(
    client: &reqwest::Client,
    auth: &ProxmoxAuth,
    base_url: &str,
    vm: &ClusterVmResource,
) -> Vec<IpCandidate> {
    match vm.kind {
        PveGuestKind::Lxc => {
            let url = format!(
                "{base_url}/api2/json/nodes/{}/lxc/{}/interfaces",
                vm.node, vm.vmid
            );
            let Ok(resp) = auth.apply(client.get(&url)).send().await else {
                return Vec::new();
            };
            if !resp.status().is_success() {
                return Vec::new();
            }
            let Ok(body) = resp.json::<Value>().await else {
                return Vec::new();
            };
            parse_lxc_interface_candidates(&body)
        }
        PveGuestKind::Qemu => {
            let url = format!(
                "{base_url}/api2/json/nodes/{}/qemu/{}/agent",
                vm.node, vm.vmid
            );
            let Ok(resp) = auth
                .apply(client.post(&url))
                .json(&serde_json::json!({ "command": "network-get-interfaces" }))
                .send()
                .await
            else {
                return Vec::new();
            };
            if !resp.status().is_success() {
                return Vec::new();
            }
            let Ok(body) = resp.json::<Value>().await else {
                return Vec::new();
            };
            parse_qemu_agent_interface_candidates(&body)
        }
        PveGuestKind::Node => Vec::new(),
    }
}

async fn fetch_cloud_init_candidates(
    client: &reqwest::Client,
    auth: &ProxmoxAuth,
    base_url: &str,
    vm: &ClusterVmResource,
) -> Vec<IpCandidate> {
    if !matches!(vm.kind, PveGuestKind::Qemu | PveGuestKind::Lxc) {
        return Vec::new();
    }
    let url = format!(
        "{base_url}/api2/json/nodes/{}/{}/{}/config",
        vm.node, vm.kind, vm.vmid
    );
    let Ok(resp) = auth.apply(client.get(&url)).send().await else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(body) = resp.json::<Value>().await else {
        return Vec::new();
    };
    parse_cloud_init_ipconfigs(&body)
}

fn extract_endpoint_host(endpoint: &str) -> Option<String> {
    let candidate = if endpoint.contains("://") {
        endpoint.to_string()
    } else {
        format!("https://{endpoint}")
    };
    let url = reqwest::Url::parse(&candidate).ok()?;
    let raw = url.host_str()?;
    Some(
        raw.strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(raw)
            .to_string(),
    )
}

fn is_tls_certificate_error(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        let display = cause.to_string().to_ascii_lowercase();
        let debug = format!("{cause:?}").to_ascii_lowercase();
        let markers = [
            "certificate",
            "unknown issuer",
            "self-signed",
            "self signed",
            "fingerprint mismatch",
            "invalidcertificate",
            "unknownissuer",
            "badcertificate",
        ];
        markers
            .iter()
            .any(|m| display.contains(m) || debug.contains(m))
    })
}
