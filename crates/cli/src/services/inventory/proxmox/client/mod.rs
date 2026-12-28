//! HTTP client, multi-node failover, and cluster discovery for Proxmox VE.

mod api;
mod parse;

use self::api::{
    discover_guest_ip, extract_endpoint_host, fetch_cluster_snapshot, is_tls_certificate_error,
};
pub(super) use self::parse::{build_node_discovered_host, build_vm_discovered_host};
use super::{ProxmoxAuth, ProxmoxConfig};
use crate::models::DiscoveredHost;
use crate::services::inventory::discover::SourceTestResult;
use crate::services::inventory::tls::{
    TlsPolicy, build_http_client, probe_server_cert_fingerprint,
};
use anyhow::{Context, Result, anyhow, bail};
use futures_util::stream::{self, StreamExt};
use serde_json::Value;
use std::time::Duration;

pub(super) const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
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
