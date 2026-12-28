use super::{DigitalOceanProvider, HTTP_TIMEOUT, MAX_PAGES, resolve_api_token};
use crate::models::{DiscoveredHost, ProviderMeta, Source};
use crate::services::inventory::discover::SourceTestResult;
use crate::services::inventory::proxmox::block_on_sync;
use crate::services::inventory::tls::{self, TlsPolicy};
use crate::services::inventory::{InventoryProvider, config_str, run_command};
use anyhow::{Context, Result, bail};
use serde_json::Value;

const DIGITALOCEAN_API_BASE: &str = "https://api.digitalocean.com/v2";

impl InventoryProvider for DigitalOceanProvider {
    fn fetch(&self, source: &Source) -> Result<Vec<DiscoveredHost>> {
        let user = config_str(&source.config, "user");
        let address = config_str(&source.config, "address").unwrap_or_else(|| "public".into());
        if let Some(token) = resolve_api_token(source, "DIGITALOCEAN_ACCESS_TOKEN")? {
            return block_on_sync(
                async move { fetch_do_api(token.as_str(), &address, user).await },
            );
        }
        let output = run_command(
            "doctl",
            &[
                "compute".into(),
                "droplet".into(),
                "list".into(),
                "--output".into(),
                "json".into(),
            ],
            "configure 'api_token', set DIGITALOCEAN_ACCESS_TOKEN, or install the DigitalOcean CLI (doctl)",
        )?;
        let value: Value =
            serde_json::from_str(&output).context("doctl droplet list returned invalid JSON")?;
        Ok(parse_do_droplets(&value, &address, user))
    }

    fn test_connection(&self, source: &Source) -> Result<SourceTestResult> {
        if let Some(token) = resolve_api_token(source, "DIGITALOCEAN_ACCESS_TOKEN")? {
            return block_on_sync(async move { test_do_api(token.as_str()).await });
        }
        let hosts = self.fetch(source)?;
        Ok(SourceTestResult {
            ok: true,
            summary: format!("Connected via doctl CLI ({} droplet(s))", hosts.len()),
            host_count: hosts.len(),
            guest_count: hosts.len(),
            ..Default::default()
        })
    }
}

async fn test_do_api(token: &str) -> Result<SourceTestResult> {
    let client = tls::build_http_client(&TlsPolicy::Verify, HTTP_TIMEOUT)?;
    let url = format!("{DIGITALOCEAN_API_BASE}/droplets?per_page=1&page=1");
    let resp = client
        .get(&url)
        .bearer_auth(token)
        .send()
        .await
        .context("DigitalOcean API request failed")?;
    let status = resp.status();
    if !status.is_success() {
        bail!("DigitalOcean API authentication failed with HTTP {status}");
    }
    let body: Value = resp
        .json()
        .await
        .context("invalid JSON from DigitalOcean API")?;
    let total = body
        .pointer("/meta/total")
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .unwrap_or_else(|| {
            body.get("droplets")
                .and_then(Value::as_array)
                .map_or(0, Vec::len)
        });
    Ok(SourceTestResult {
        ok: true,
        summary: format!("Connected to DigitalOcean API ({total} droplet(s))"),
        host_count: total,
        guest_count: total,
        ..Default::default()
    })
}

async fn fetch_do_api(
    token: &str,
    address: &str,
    user: Option<String>,
) -> Result<Vec<DiscoveredHost>> {
    let client = tls::build_http_client(&TlsPolicy::Verify, HTTP_TIMEOUT)?;
    let mut hosts = Vec::new();
    let mut page: u32 = 1;

    while page <= MAX_PAGES {
        let url = format!("{DIGITALOCEAN_API_BASE}/droplets?per_page=100&page={page}");
        let resp = client
            .get(&url)
            .bearer_auth(token)
            .send()
            .await
            .with_context(|| format!("DigitalOcean API request failed (page {page})"))?;
        let status = resp.status();
        if !status.is_success() {
            bail!("DigitalOcean API returned HTTP {status}");
        }
        let body: Value = resp
            .json()
            .await
            .context("invalid JSON from DigitalOcean API")?;
        let mut page_hosts = parse_do_droplets(&body, address, user.clone());
        let empty = page_hosts.is_empty();
        hosts.append(&mut page_hosts);

        let has_next = body
            .pointer("/links/pages/next")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty());
        if has_next && !empty {
            page += 1;
        } else {
            break;
        }
    }

    Ok(hosts)
}

pub(crate) fn parse_do_droplets(
    value: &Value,
    address: &str,
    user: Option<String>,
) -> Vec<DiscoveredHost> {
    let mut hosts = Vec::new();
    let Some(droplets) = value
        .as_array()
        .or_else(|| value.get("droplets").and_then(Value::as_array))
    else {
        return hosts;
    };
    for d in droplets {
        let Some(name) = d.get("name").and_then(Value::as_str) else {
            continue;
        };
        let id = d
            .get("id")
            .map(|v| match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .unwrap_or_else(|| name.to_string());
        let v4 = d
            .pointer("/networks/v4")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let public = v4
            .iter()
            .find(|n| n.get("type").and_then(Value::as_str) == Some("public"))
            .and_then(|n| n.get("ip_address").and_then(Value::as_str));
        let private = v4
            .iter()
            .find(|n| n.get("type").and_then(Value::as_str) == Some("private"))
            .and_then(|n| n.get("ip_address").and_then(Value::as_str));
        let host = match address {
            "private" => private.or(public),
            _ => public.or(private),
        };
        let Some(host_addr) = host else { continue };
        let region = d
            .pointer("/region/slug")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let status = d
            .get("status")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);
        let cpus = d
            .get("vcpus")
            .and_then(Value::as_u64)
            .and_then(|c| u32::try_from(c).ok());
        let memory_mb = d.get("memory").and_then(Value::as_u64);

        let mut tags = vec!["digitalocean".to_string()];
        if let Some(ref reg) = region {
            tags.push(reg.clone());
        }
        if let Some(arr) = d.get("tags").and_then(Value::as_array) {
            for t in arr.iter().filter_map(Value::as_str) {
                tags.push(t.to_string());
            }
        }
        hosts.push(DiscoveredHost {
            external_id: id.clone(),
            name: name.to_string(),
            host: host_addr.to_string(),
            user: user.clone(),
            tags,
            provider_meta: Some(ProviderMeta {
                provider: Some("digitalocean".to_string()),
                node: region,
                resource_kind: Some("droplet".to_string()),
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
