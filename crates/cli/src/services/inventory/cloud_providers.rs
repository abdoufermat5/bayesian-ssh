//! Additional cloud & infrastructure inventory providers:
//! Terraform state, Kubernetes nodes/pods, Azure VMs, Hetzner Cloud, and DigitalOcean.

use super::discover::SourceTestResult;
use super::proxmox::block_on_sync;
use super::secrets::SourceSecretStore;
use super::tls::{self, TlsPolicy};
use super::{InventoryProvider, config_str, expand_tilde, run_command};
use crate::models::{DiscoveredHost, ProviderMeta, Source};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
const TERRAFORM_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_PAGES: u32 = 200;
const HETZNER_API_BASE: &str = "https://api.hetzner.cloud/v1";
const DIGITALOCEAN_API_BASE: &str = "https://api.digitalocean.com/v2";

pub struct TerraformProvider;
pub struct KubernetesProvider;
pub struct AzureProvider;
pub struct HetznerProvider;
pub struct DigitalOceanProvider;

impl InventoryProvider for TerraformProvider {
    fn fetch(&self, source: &Source) -> Result<Vec<DiscoveredHost>> {
        let user = config_str(&source.config, "user");
        let address = config_str(&source.config, "address").unwrap_or_else(|| "private".into());
        let raw = if let Some(path) = config_str(&source.config, "path") {
            let expanded = expand_tilde(&path);
            if expanded.is_dir() {
                run_terraform_show_in_dir(&expanded)?
            } else {
                std::fs::read_to_string(&expanded).with_context(|| {
                    format!("failed to read terraform state at {}", expanded.display())
                })?
            }
        } else {
            run_command(
                "terraform",
                &["show".into(), "-json".into()],
                "install Terraform CLI or pass --path to a .tfstate file",
            )?
        };
        let value: Value = serde_json::from_str(&raw).context("invalid Terraform state JSON")?;
        Ok(parse_terraform_state(&value, &address, user))
    }
}

fn run_terraform_show_in_dir(dir: &Path) -> Result<String> {
    let mut child = match Command::new("terraform")
        .current_dir(dir)
        .args(["show", "-json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            bail!("`terraform` not found in PATH — install Terraform CLI or pass a .tfstate file")
        }
        Err(e) => bail!(
            "failed to run `terraform show -json` in {}: {}",
            dir.display(),
            e
        ),
    };

    let mut stdout = child.stdout.take().expect("stdout is piped");
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let out_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let err_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf);
        buf
    });

    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() >= TERRAFORM_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            let _ = out_reader.join();
            let _ = err_reader.join();
            bail!("`terraform show -json` timed out after 60s");
        }
        std::thread::sleep(Duration::from_millis(50));
    };

    let stdout = out_reader.join().unwrap_or_default();
    let stderr = err_reader.join().unwrap_or_default();
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr);
        let stderr = stderr.trim();
        if stderr.is_empty() {
            bail!("`terraform show -json` exited with status {status}");
        }
        bail!("`terraform show -json` failed: {stderr}");
    }
    Ok(String::from_utf8_lossy(&stdout).into_owned())
}

fn collect_tf_module_resources<'a>(module: &'a Value, out: &mut Vec<&'a Value>) {
    if let Some(arr) = module.get("resources").and_then(Value::as_array) {
        out.extend(arr.iter());
    }
    if let Some(children) = module.get("child_modules").and_then(Value::as_array) {
        for child in children {
            collect_tf_module_resources(child, out);
        }
    }
}

pub(crate) fn parse_terraform_state(
    value: &Value,
    address: &str,
    user: Option<String>,
) -> Vec<DiscoveredHost> {
    let mut hosts = Vec::new();
    // Support both raw `.tfstate` (`resources`) and `terraform show -json`
    // (`values.root_module`, recursively walking `child_modules`).
    let mut resources: Vec<&Value> = Vec::new();
    if let Some(arr) = value.get("resources").and_then(Value::as_array) {
        resources.extend(arr.iter());
    } else if let Some(root_module) = value.pointer("/values/root_module") {
        collect_tf_module_resources(root_module, &mut resources);
    }

    for res in resources {
        let rtype = res.get("type").and_then(Value::as_str).unwrap_or_default();
        if !matches!(
            rtype,
            "aws_instance"
                | "google_compute_instance"
                | "azurerm_linux_virtual_machine"
                | "hcloud_server"
                | "digitalocean_droplet"
        ) {
            continue;
        }
        let rname = res.get("name").and_then(Value::as_str).unwrap_or("host");
        let instances: Vec<&Value> =
            if let Some(arr) = res.get("instances").and_then(Value::as_array) {
                arr.iter().filter_map(|i| i.get("attributes")).collect()
            } else if let Some(vals) = res.get("values") {
                vec![vals]
            } else {
                Vec::new()
            };

        for (idx, attrs) in instances.into_iter().enumerate() {
            let ip = pick_tf_ip(attrs, address);
            let Some(host_addr) = ip else { continue };
            let id = attrs
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{rtype}.{rname}.{idx}"));
            let name = attrs
                .pointer("/tags/Name")
                .and_then(Value::as_str)
                .or_else(|| attrs.get("name").and_then(Value::as_str))
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{rname}-{idx}"));
            let mut tags = vec!["terraform".to_string(), rtype.to_string()];
            if let Some(tag_obj) = attrs.get("tags").and_then(Value::as_object) {
                for (k, v) in tag_obj {
                    if let Some(vs) = v.as_str() {
                        tags.push(format!("{k}:{vs}"));
                    }
                }
            }
            hosts.push(DiscoveredHost {
                external_id: id.clone(),
                name,
                host: host_addr,
                user: user.clone(),
                tags,
                provider_meta: Some(ProviderMeta {
                    provider: Some("terraform".to_string()),
                    resource_kind: Some(rtype.to_string()),
                    resource_id: Some(id),
                    ..Default::default()
                }),
                ..Default::default()
            });
        }
    }
    hosts
}

fn pick_tf_ip(attrs: &Value, address: &str) -> Option<String> {
    let private = attrs
        .get("private_ip")
        .or_else(|| attrs.get("private_ip_address"))
        .or_else(|| attrs.get("ipv4_address_private"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let public = attrs
        .get("public_ip")
        .or_else(|| attrs.get("public_ip_address"))
        .or_else(|| attrs.get("ipv4_address"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    match address {
        "public" => public.or(private).map(str::to_owned),
        _ => private.or(public).map(str::to_owned),
    }
}

impl InventoryProvider for KubernetesProvider {
    fn fetch(&self, source: &Source) -> Result<Vec<DiscoveredHost>> {
        let user = config_str(&source.config, "user");
        let address = config_str(&source.config, "address").unwrap_or_else(|| "internal".into());
        let profile = config_str(&source.config, "profile");
        let mode = config_str(&source.config, "mode")
            .unwrap_or_else(|| "nodes".into())
            .to_ascii_lowercase();
        if !matches!(mode.as_str(), "nodes" | "pods" | "both") {
            bail!(
                "kubernetes source '{}' has invalid mode '{}' (expected nodes, pods, or both)",
                source.name,
                mode
            );
        }

        let mut hosts = Vec::new();
        if mode == "nodes" || mode == "both" {
            let mut args = vec!["get".into(), "nodes".into(), "-o".into(), "json".into()];
            if let Some(ref ctx) = profile {
                args.push("--context".into());
                args.push(ctx.clone());
            }
            let output = run_command("kubectl", &args, "install kubectl")?;
            let value: Value =
                serde_json::from_str(&output).context("kubectl get nodes returned invalid JSON")?;
            hosts.extend(parse_k8s_nodes(
                &value,
                &address,
                user.clone(),
                profile.as_deref(),
            ));
        }

        if mode == "pods" || mode == "both" {
            let mut args = vec!["get".into(), "pods".into(), "-o".into(), "json".into()];
            if let Some(ref ctx) = profile {
                args.push("--context".into());
                args.push(ctx.clone());
            }
            if let Some(ns) = config_str(&source.config, "namespace") {
                args.push("-n".into());
                args.push(ns);
            } else {
                args.push("-A".into());
            }
            if let Some(selector) = config_str(&source.config, "label_selector") {
                args.push("-l".into());
                args.push(selector);
            }
            let output = run_command("kubectl", &args, "install kubectl")?;
            let value: Value =
                serde_json::from_str(&output).context("kubectl get pods returned invalid JSON")?;
            hosts.extend(parse_k8s_pods(&value, profile.as_deref(), user));
        }

        Ok(hosts)
    }
}

pub(crate) fn parse_k8s_nodes(
    value: &Value,
    address: &str,
    user: Option<String>,
    cluster: Option<&str>,
) -> Vec<DiscoveredHost> {
    let mut hosts = Vec::new();
    let Some(items) = value.get("items").and_then(Value::as_array) else {
        return hosts;
    };
    for node in items {
        let Some(name) = node.pointer("/metadata/name").and_then(Value::as_str) else {
            continue;
        };
        let uid = node
            .pointer("/metadata/uid")
            .and_then(Value::as_str)
            .unwrap_or(name);
        let addrs = node
            .pointer("/status/addresses")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let internal = addrs
            .iter()
            .find(|a| a.get("type").and_then(Value::as_str) == Some("InternalIP"))
            .and_then(|a| a.get("address").and_then(Value::as_str));
        let external = addrs
            .iter()
            .find(|a| a.get("type").and_then(Value::as_str) == Some("ExternalIP"))
            .and_then(|a| a.get("address").and_then(Value::as_str));
        let host = match address {
            "external" | "public" => external.or(internal),
            _ => internal.or(external),
        };
        let Some(host_addr) = host else { continue };
        let status = node
            .pointer("/status/conditions")
            .and_then(Value::as_array)
            .and_then(|conds| {
                conds
                    .iter()
                    .find(|c| c.get("type").and_then(Value::as_str) == Some("Ready"))
            })
            .and_then(|c| c.get("status").and_then(Value::as_str))
            .map(|st| {
                if st == "True" {
                    "ready".to_string()
                } else {
                    "not_ready".to_string()
                }
            });
        let mut tags = vec!["k8s".to_string()];
        if let Some(labels) = node.pointer("/metadata/labels").and_then(Value::as_object) {
            for k in labels.keys() {
                if let Some(role) = k.strip_prefix("node-role.kubernetes.io/")
                    && !role.is_empty()
                {
                    tags.push(format!("role:{role}"));
                }
            }
        }
        hosts.push(DiscoveredHost {
            external_id: uid.to_string(),
            name: name.to_string(),
            host: host_addr.to_string(),
            user: user.clone(),
            tags,
            provider_meta: Some(ProviderMeta {
                provider: Some("kubernetes".to_string()),
                cluster: cluster.map(str::to_owned),
                node: Some(name.to_string()),
                resource_kind: Some("node".to_string()),
                resource_id: Some(uid.to_string()),
                status,
                ..Default::default()
            }),
            ..Default::default()
        });
    }
    hosts
}

pub(crate) fn parse_k8s_pods(
    value: &Value,
    cluster: Option<&str>,
    user: Option<String>,
) -> Vec<DiscoveredHost> {
    let mut hosts = Vec::new();
    let Some(items) = value.get("items").and_then(Value::as_array) else {
        return hosts;
    };
    let ctx_or_default = cluster
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("default");

    for pod in items {
        let phase = pod
            .pointer("/status/phase")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !phase.eq_ignore_ascii_case("Running") {
            continue;
        }
        let Some(name) = pod
            .pointer("/metadata/name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let ns = pod
            .pointer("/metadata/namespace")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("default");
        let uid = pod
            .pointer("/metadata/uid")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(name);
        let node_name = pod
            .pointer("/spec/nodeName")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let host_uri = format!("k8s://{ctx_or_default}/{ns}/{name}");
        let mut tags = vec!["k8s".to_string(), "pod".to_string(), format!("ns:{ns}")];
        if let Some(labels) = pod.pointer("/metadata/labels").and_then(Value::as_object) {
            for (k, v) in labels {
                if let Some(vs) = v.as_str()
                    && !vs.is_empty()
                {
                    tags.push(format!("label:{k}={vs}"));
                }
            }
        }

        hosts.push(DiscoveredHost {
            external_id: format!("pod:{uid}"),
            name: name.to_string(),
            host: host_uri.clone(),
            user: user.clone(),
            tags,
            console_uri: Some(host_uri),
            provider_meta: Some(ProviderMeta {
                provider: Some("kubernetes".to_string()),
                cluster: cluster.map(str::to_owned),
                node: node_name,
                pool: Some(ns.to_string()),
                resource_kind: Some("pod".to_string()),
                resource_id: Some(uid.to_string()),
                status: Some(phase.to_ascii_lowercase()),
                ..Default::default()
            }),
            ..Default::default()
        });
    }
    hosts
}

impl InventoryProvider for AzureProvider {
    fn fetch(&self, source: &Source) -> Result<Vec<DiscoveredHost>> {
        let user = config_str(&source.config, "user");
        let address = config_str(&source.config, "address").unwrap_or_else(|| "private".into());
        let subscription = config_str(&source.config, "subscription");
        let resource_group = config_str(&source.config, "resource_group");
        let mut args = vec![
            "vm".into(),
            "list".into(),
            "-d".into(),
            "--output".into(),
            "json".into(),
        ];
        if let Some(ref sub) = subscription {
            args.push("--subscription".into());
            args.push(sub.clone());
        }
        if let Some(ref rg) = resource_group {
            args.push("-g".into());
            args.push(rg.clone());
        }
        let output = run_command("az", &args, "install the Azure CLI")?;
        let value: Value =
            serde_json::from_str(&output).context("az vm list returned invalid JSON")?;
        Ok(parse_azure_vms(
            &value,
            &address,
            user,
            subscription.as_deref(),
        ))
    }
}

pub(crate) fn parse_azure_vms(
    value: &Value,
    address: &str,
    user: Option<String>,
    subscription: Option<&str>,
) -> Vec<DiscoveredHost> {
    let mut hosts = Vec::new();
    let Some(vms) = value.as_array() else {
        return hosts;
    };
    for vm in vms {
        let state = vm.get("powerState").and_then(Value::as_str).unwrap_or("");
        if !state.is_empty() && !state.to_ascii_lowercase().contains("running") {
            continue;
        }
        let Some(name) = vm.get("name").and_then(Value::as_str) else {
            continue;
        };
        let id = vm.get("id").and_then(Value::as_str).unwrap_or(name);
        let private = vm
            .get("privateIps")
            .and_then(Value::as_str)
            .and_then(|s| s.split(',').next())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let public = vm
            .get("publicIps")
            .and_then(Value::as_str)
            .and_then(|s| s.split(',').next())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let host = match address {
            "public" => public.or(private),
            _ => private.or(public),
        };
        let Some(host_addr) = host else { continue };
        let location = vm
            .get("location")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let resource_group = vm
            .get("resourceGroup")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let mut tags = vec!["azure".to_string()];
        if let Some(ref loc) = location {
            tags.push(loc.clone());
        }
        if let Some(ref rg) = resource_group {
            tags.push(format!("rg:{rg}"));
        }
        hosts.push(DiscoveredHost {
            external_id: id.to_string(),
            name: name.to_string(),
            host: host_addr.to_string(),
            user: user.clone(),
            tags,
            provider_meta: Some(ProviderMeta {
                provider: Some("azure".to_string()),
                cluster: subscription.map(str::to_owned),
                node: location,
                pool: resource_group,
                resource_kind: Some("vm".to_string()),
                resource_id: Some(id.to_string()),
                status: (!state.is_empty()).then(|| state.to_ascii_lowercase()),
                ..Default::default()
            }),
            ..Default::default()
        });
    }
    hosts
}

fn resolve_api_token(source: &Source, env_fallback: &str) -> Result<Option<Zeroizing<String>>> {
    if let Some(token) =
        SourceSecretStore::new().resolve_config_secret(source.id, &source.config, "api_token")?
        && !token.as_str().trim().is_empty()
    {
        return Ok(Some(Zeroizing::new(token.as_str().trim().to_owned())));
    }
    if let Ok(env_val) = std::env::var(env_fallback) {
        let trimmed = env_val.trim();
        if !trimmed.is_empty() {
            return Ok(Some(Zeroizing::new(trimmed.to_owned())));
        }
    }
    Ok(None)
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_terraform_k8s_azure_hetzner_do() {
        let tf = json!({
            "resources": [{
                "type": "aws_instance",
                "name": "web",
                "instances": [{
                    "attributes": {
                        "id": "i-abc123",
                        "private_ip": "10.0.1.10",
                        "public_ip": "54.1.2.3",
                        "tags": { "Name": "web-prod", "env": "prod" }
                    }
                }]
            }]
        });
        let tf_hosts = parse_terraform_state(&tf, "private", Some("ubuntu".into()));
        assert_eq!(tf_hosts.len(), 1);
        assert_eq!(tf_hosts[0].name, "web-prod");
        assert_eq!(tf_hosts[0].host, "10.0.1.10");
        assert_eq!(
            tf_hosts[0]
                .provider_meta
                .as_ref()
                .and_then(|m| m.provider.as_deref()),
            Some("terraform")
        );

        let k8s = json!({
            "items": [{
                "metadata": { "name": "node-1", "uid": "u-1", "labels": { "node-role.kubernetes.io/worker": "" } },
                "status": {
                    "addresses": [{ "type": "InternalIP", "address": "10.240.0.5" }],
                    "conditions": [{ "type": "Ready", "status": "True" }]
                }
            }]
        });
        let k8s_hosts = parse_k8s_nodes(&k8s, "internal", None, Some("prod-cluster"));
        assert_eq!(k8s_hosts.len(), 1);
        assert_eq!(k8s_hosts[0].host, "10.240.0.5");
        assert!(k8s_hosts[0].tags.contains(&"role:worker".to_string()));
        let k8s_meta = k8s_hosts[0].provider_meta.as_ref().expect("k8s meta");
        assert_eq!(k8s_meta.provider.as_deref(), Some("kubernetes"));
        assert_eq!(k8s_meta.cluster.as_deref(), Some("prod-cluster"));
        assert_eq!(k8s_meta.resource_kind.as_deref(), Some("node"));
        assert_eq!(k8s_meta.status.as_deref(), Some("ready"));

        let az = json!([{
            "id": "/sub/1/vm/db1",
            "name": "db-az-1",
            "powerState": "VM running",
            "privateIps": "10.1.0.4",
            "location": "westeurope",
            "resourceGroup": "rg-prod"
        }]);
        let az_hosts = parse_azure_vms(&az, "private", None, Some("sub-1"));
        assert_eq!(az_hosts.len(), 1);
        assert_eq!(az_hosts[0].name, "db-az-1");
        let az_meta = az_hosts[0].provider_meta.as_ref().expect("az meta");
        assert_eq!(az_meta.provider.as_deref(), Some("azure"));
        assert_eq!(az_meta.cluster.as_deref(), Some("sub-1"));
        assert_eq!(az_meta.node.as_deref(), Some("westeurope"));
        assert_eq!(az_meta.pool.as_deref(), Some("rg-prod"));

        let hz = json!({
            "servers": [{
                "id": 42,
                "name": "app-hz",
                "status": "running",
                "public_net": { "ipv4": { "ip": "95.216.1.2" } },
                "datacenter": { "name": "fsn1-dc14" },
                "server_type": { "cores": 4, "memory": 8.0 }
            }]
        });
        let hz_hosts = parse_hetzner_servers(&hz, "public", None);
        assert_eq!(hz_hosts.len(), 1);
        assert_eq!(hz_hosts[0].host, "95.216.1.2");
        let hz_meta = hz_hosts[0].provider_meta.as_ref().expect("hetzner meta");
        assert_eq!(hz_meta.provider.as_deref(), Some("hetzner"));
        assert_eq!(hz_meta.node.as_deref(), Some("fsn1-dc14"));
        assert_eq!(hz_meta.resource_kind.as_deref(), Some("server"));
        assert_eq!(hz_meta.status.as_deref(), Some("running"));
        assert_eq!(hz_meta.cpus, Some(4));
        assert_eq!(hz_meta.memory_mb, Some(8192));

        let do_json = json!({
            "droplets": [{
                "id": 99,
                "name": "worker-do",
                "status": "active",
                "vcpus": 2,
                "memory": 4096,
                "region": { "slug": "fra1" },
                "tags": ["prod"],
                "networks": { "v4": [{ "type": "public", "ip_address": "164.90.1.2" }] }
            }]
        });
        let do_hosts = parse_do_droplets(&do_json, "public", None);
        assert_eq!(do_hosts.len(), 1);
        assert_eq!(do_hosts[0].host, "164.90.1.2");
        let do_meta = do_hosts[0].provider_meta.as_ref().expect("do meta");
        assert_eq!(do_meta.provider.as_deref(), Some("digitalocean"));
        assert_eq!(do_meta.node.as_deref(), Some("fra1"));
        assert_eq!(do_meta.resource_kind.as_deref(), Some("droplet"));
        assert_eq!(do_meta.status.as_deref(), Some("active"));
        assert_eq!(do_meta.cpus, Some(2));
        assert_eq!(do_meta.memory_mb, Some(4096));
    }

    #[test]
    fn parses_terraform_child_modules_recursively() {
        let tf_show = json!({
            "values": {
                "root_module": {
                    "resources": [{
                        "type": "aws_instance",
                        "name": "root_web",
                        "values": {
                            "id": "i-root",
                            "private_ip": "10.0.0.1",
                            "tags": { "Name": "root-web" }
                        }
                    }],
                    "child_modules": [{
                        "address": "module.app",
                        "resources": [{
                            "type": "hcloud_server",
                            "name": "api",
                            "values": {
                                "id": "42",
                                "name": "child-api",
                                "ipv4_address": "95.216.10.20"
                            }
                        }],
                        "child_modules": [{
                            "address": "module.app.module.db",
                            "resources": [{
                                "type": "digitalocean_droplet",
                                "name": "pg",
                                "values": {
                                    "id": "99",
                                    "name": "grandchild-pg",
                                    "ipv4_address_private": "10.10.0.5"
                                }
                            }]
                        }]
                    }]
                }
            }
        });
        let hosts = parse_terraform_state(&tf_show, "private", None);
        assert_eq!(hosts.len(), 3);
        let names: Vec<&str> = hosts.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(names, ["root-web", "child-api", "grandchild-pg"]);
    }

    #[test]
    fn parses_k8s_running_pods_and_skips_non_running() {
        let pods = json!({
            "items": [
                {
                    "metadata": {
                        "name": "web-7f9",
                        "namespace": "apps",
                        "uid": "pod-uid-1",
                        "labels": { "app": "web" }
                    },
                    "spec": { "nodeName": "node-a" },
                    "status": { "phase": "Running" }
                },
                {
                    "metadata": {
                        "name": "job-done",
                        "namespace": "batch",
                        "uid": "pod-uid-2"
                    },
                    "spec": { "nodeName": "node-b" },
                    "status": { "phase": "Succeeded" }
                }
            ]
        });

        let hosts = parse_k8s_pods(&pods, Some("eks-prod"), Some("app".into()));
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].external_id, "pod:pod-uid-1");
        assert_eq!(hosts[0].host, "k8s://eks-prod/apps/web-7f9");
        assert_eq!(
            hosts[0].console_uri.as_deref(),
            Some("k8s://eks-prod/apps/web-7f9")
        );
        assert!(hosts[0].tags.contains(&"ns:apps".to_string()));
        assert!(hosts[0].tags.contains(&"pod".to_string()));
        let meta = hosts[0].provider_meta.as_ref().expect("pod meta");
        assert_eq!(meta.provider.as_deref(), Some("kubernetes"));
        assert_eq!(meta.cluster.as_deref(), Some("eks-prod"));
        assert_eq!(meta.node.as_deref(), Some("node-a"));
        assert_eq!(meta.pool.as_deref(), Some("apps"));
        assert_eq!(meta.resource_kind.as_deref(), Some("pod"));
        assert_eq!(meta.status.as_deref(), Some("running"));
    }
}
