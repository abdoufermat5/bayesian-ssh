//! HTTP client, authentication, and action execution for Proxmox VE.

use super::parsers::{parse_cluster_resources, parse_lxc_interfaces, parse_qemu_agent_interfaces};
use super::{ClusterVmResource, ProxmoxAction, ProxmoxAuth, ProxmoxConfig, PveGuestKind};
use crate::models::DiscoveredHost;
use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;
use std::time::Duration;

const HTTP_TIMEOUT: Duration = Duration::from_secs(20);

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

pub(super) async fn fetch_async(cfg: &ProxmoxConfig) -> Result<Vec<DiscoveredHost>> {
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
