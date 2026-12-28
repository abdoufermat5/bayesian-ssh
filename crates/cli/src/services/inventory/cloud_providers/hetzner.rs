use super::{HTTP_TIMEOUT, HetznerProvider, MAX_PAGES, resolve_api_token};
use crate::models::{DiscoveredHost, ProviderMeta, Source};
use crate::services::inventory::discover::SourceTestResult;
use crate::services::inventory::proxmox::block_on_sync;
use crate::services::inventory::tls::{self, TlsPolicy};
use crate::services::inventory::{InventoryProvider, config_str, run_command};
use anyhow::{Context, Result, bail};
use serde_json::Value;

const HETZNER_API_BASE: &str = "https://api.hetzner.cloud/v1";

impl InventoryProvider for HetznerProvider {
    fn fetch(&self, source: &Source) -> Result<Vec<DiscoveredHost>> {
        let user = config_str(&source.config, "user");
        let address = config_str(&source.config, "address").unwrap_or_else(|| "public".into());
        if let Some(token) = resolve_api_token(source, "HCLOUD_TOKEN")? {
            return block_on_sync(async move {
                fetch_hetzner_api(token.as_str(), &address, user).await
            });
        }
        let output = run_command(
            "hcloud",
            &["server".into(), "list".into(), "-o".into(), "json".into()],
            "configure 'api_token', set HCLOUD_TOKEN, or install the Hetzner Cloud CLI (hcloud)",
        )?;
        let value: Value =
            serde_json::from_str(&output).context("hcloud server list returned invalid JSON")?;
        Ok(parse_hetzner_servers(&value, &address, user))
    }

    fn test_connection(&self, source: &Source) -> Result<SourceTestResult> {
        if let Some(token) = resolve_api_token(source, "HCLOUD_TOKEN")? {
            return block_on_sync(async move { test_hetzner_api(token.as_str()).await });
        }
        let hosts = self.fetch(source)?;
        Ok(SourceTestResult {
            ok: true,
            summary: format!("Connected via hcloud CLI ({} server(s))", hosts.len()),
            host_count: hosts.len(),
            guest_count: hosts.len(),
            ..Default::default()
        })
    }
}

async fn test_hetzner_api(token: &str) -> Result<SourceTestResult> {
    let client = tls::build_http_client(&TlsPolicy::Verify, HTTP_TIMEOUT)?;
    let url = format!("{HETZNER_API_BASE}/servers?per_page=1&page=1");
    let resp = client
        .get(&url)
        .bearer_auth(token)
        .send()
        .await
        .context("Hetzner Cloud API request failed")?;
    let status = resp.status();
    if !status.is_success() {
        bail!("Hetzner Cloud API authentication failed with HTTP {status}");
    }
    let body: Value = resp
        .json()
        .await
        .context("invalid JSON from Hetzner Cloud API")?;
    let total = body
        .pointer("/meta/pagination/total_entries")
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .unwrap_or_else(|| {
            body.get("servers")
                .and_then(Value::as_array)
                .map_or(0, Vec::len)
        });
    Ok(SourceTestResult {
        ok: true,
        summary: format!("Connected to Hetzner Cloud API ({total} server(s))"),
        host_count: total,
        guest_count: total,
        ..Default::default()
    })
}

async fn fetch_hetzner_api(
    token: &str,
    address: &str,
    user: Option<String>,
) -> Result<Vec<DiscoveredHost>> {
    let client = tls::build_http_client(&TlsPolicy::Verify, HTTP_TIMEOUT)?;
    let mut hosts = Vec::new();
    let mut page: u32 = 1;

    while page <= MAX_PAGES {
        let url = format!("{HETZNER_API_BASE}/servers?per_page=50&page={page}");
        let resp = client
            .get(&url)
            .bearer_auth(token)
            .send()
            .await
            .with_context(|| format!("Hetzner Cloud API request failed (page {page})"))?;
        let status = resp.status();
        if !status.is_success() {
            bail!("Hetzner Cloud API returned HTTP {status}");
        }
        let body: Value = resp
            .json()
            .await
            .context("invalid JSON from Hetzner Cloud API")?;
        let mut page_hosts = parse_hetzner_servers(&body, address, user.clone());
        let empty = page_hosts.is_empty();
        hosts.append(&mut page_hosts);

        let next_page = body
            .pointer("/meta/pagination/next_page")
            .and_then(Value::as_u64);
        match next_page {
            Some(next) if !empty => page = next as u32,
            _ => break,
        }
    }

    Ok(hosts)
}

pub(crate) fn parse_hetzner_servers(
    value: &Value,
    address: &str,
    user: Option<String>,
) -> Vec<DiscoveredHost> {
    let mut hosts = Vec::new();
    let Some(servers) = value
        .as_array()
        .or_else(|| value.get("servers").and_then(Value::as_array))
    else {
        return hosts;
    };
    for srv in servers {
        let Some(name) = srv.get("name").and_then(Value::as_str) else {
            continue;
        };
        let id = srv
            .get("id")
            .map(|v| match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .unwrap_or_else(|| name.to_string());
        let public = srv.pointer("/public_net/ipv4/ip").and_then(Value::as_str);
        let private = srv.pointer("/private_net/0/ip").and_then(Value::as_str);
        let host = match address {
            "private" => private.or(public),
            _ => public.or(private),
        };
        let Some(host_addr) = host else { continue };
        let datacenter = srv
            .pointer("/datacenter/name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let status = srv
            .get("status")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);
        let cpus = srv
            .pointer("/server_type/cores")
            .and_then(Value::as_u64)
            .and_then(|c| u32::try_from(c).ok());
        let memory_mb = srv
            .pointer("/server_type/memory")
            .and_then(Value::as_f64)
            .filter(|gb| *gb >= 0.0)
            .map(|gb| (gb * 1024.0).round() as u64);

        let mut tags = vec!["hetzner".to_string()];
        if let Some(ref dc) = datacenter {
            tags.push(dc.clone());
        }
        if let Some(labels) = srv.get("labels").and_then(Value::as_object) {
            for (k, v) in labels {
                if let Some(vs) = v.as_str() {
                    tags.push(format!("{k}:{vs}"));
                }
            }
        }
        hosts.push(DiscoveredHost {
            external_id: id.clone(),
            name: name.to_string(),
            host: host_addr.to_string(),
            user: user.clone(),
            tags,
            provider_meta: Some(ProviderMeta {
                provider: Some("hetzner".to_string()),
                node: datacenter,
                resource_kind: Some("server".to_string()),
                resource_id: Some(id),
                status,
                cpus,
                memory_mb,
                ..Default::default()
            }),
            ..Default::default()
        });
    }
    hosts
}
