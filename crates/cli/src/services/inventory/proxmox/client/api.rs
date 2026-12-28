use super::super::parsers::{
    ClusterNodeResource, ClusterStatusInfo, parse_cluster_nodes, parse_cluster_resources,
    parse_cluster_status, parse_lxc_interface_candidates, parse_qemu_agent_interface_candidates,
};
use super::super::{ClusterVmResource, ProxmoxAuth, ProxmoxConfig, PveGuestKind};
use super::authenticate_at;
use crate::services::inventory::ip_filter::{
    IpCandidate, parse_cloud_init_ipconfigs, select_best_ip,
};
use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;
use std::collections::{HashSet, VecDeque};

pub(super) struct ClusterSnapshot {
    pub(super) base_url: String,
    pub(super) auth: ProxmoxAuth,
    pub(super) status: ClusterStatusInfo,
    pub(super) nodes: Vec<ClusterNodeResource>,
    pub(super) vms: Vec<ClusterVmResource>,
}

pub(super) async fn fetch_cluster_snapshot(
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

pub(super) async fn discover_guest_ip(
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

pub(super) fn extract_endpoint_host(endpoint: &str) -> Option<String> {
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

pub(super) fn is_tls_certificate_error(err: &anyhow::Error) -> bool {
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
