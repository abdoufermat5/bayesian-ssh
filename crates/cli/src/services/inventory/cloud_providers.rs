//! Additional cloud & infrastructure inventory providers:
//! Terraform state, Kubernetes nodes, Azure VMs, Hetzner Cloud, and DigitalOcean.

use super::{InventoryProvider, config_str, expand_tilde, run_command};
use crate::models::{DiscoveredHost, Source};
use anyhow::{Context, Result};
use serde_json::Value;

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
            std::fs::read_to_string(&expanded).with_context(|| {
                format!("failed to read terraform state at {}", expanded.display())
            })?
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

pub(crate) fn parse_terraform_state(
    value: &Value,
    address: &str,
    user: Option<String>,
) -> Vec<DiscoveredHost> {
    let mut hosts = Vec::new();
    // Support both raw `.tfstate` (`resources`) and `terraform show -json` (`values.root_module.resources`).
    let resources: Vec<&Value> = if let Some(arr) = value.get("resources").and_then(Value::as_array)
    {
        arr.iter().collect()
    } else if let Some(arr) = value
        .pointer("/values/root_module/resources")
        .and_then(Value::as_array)
    {
        arr.iter().collect()
    } else {
        Vec::new()
    };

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
                external_id: id,
                name,
                host: host_addr,
                user: user.clone(),
                tags,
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
        let mut args = vec!["get".into(), "nodes".into(), "-o".into(), "json".into()];
        if let Some(ctx) = config_str(&source.config, "profile") {
            args.push("--context".into());
            args.push(ctx);
        }
        let output = run_command("kubectl", &args, "install kubectl")?;
        let value: Value =
            serde_json::from_str(&output).context("kubectl returned invalid JSON")?;
        Ok(parse_k8s_nodes(&value, &address, user))
    }
}

pub(crate) fn parse_k8s_nodes(
    value: &Value,
    address: &str,
    user: Option<String>,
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
            ..Default::default()
        });
    }
    hosts
}

impl InventoryProvider for AzureProvider {
    fn fetch(&self, source: &Source) -> Result<Vec<DiscoveredHost>> {
        let user = config_str(&source.config, "user");
        let address = config_str(&source.config, "address").unwrap_or_else(|| "private".into());
        let args = vec![
            "vm".into(),
            "list".into(),
            "-d".into(),
            "--output".into(),
            "json".into(),
        ];
        let output = run_command("az", &args, "install the Azure CLI")?;
        let value: Value =
            serde_json::from_str(&output).context("az vm list returned invalid JSON")?;
        Ok(parse_azure_vms(&value, &address, user))
    }
}

pub(crate) fn parse_azure_vms(
    value: &Value,
    address: &str,
    user: Option<String>,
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
        let mut tags = vec!["azure".to_string()];
        if let Some(loc) = vm.get("location").and_then(Value::as_str) {
            tags.push(loc.to_string());
        }
        if let Some(rg) = vm.get("resourceGroup").and_then(Value::as_str) {
            tags.push(format!("rg:{rg}"));
        }
        hosts.push(DiscoveredHost {
            external_id: id.to_string(),
            name: name.to_string(),
            host: host_addr.to_string(),
            user: user.clone(),
            tags,
            ..Default::default()
        });
    }
    hosts
}

impl InventoryProvider for HetznerProvider {
    fn fetch(&self, source: &Source) -> Result<Vec<DiscoveredHost>> {
        let user = config_str(&source.config, "user");
        let address = config_str(&source.config, "address").unwrap_or_else(|| "public".into());
        let output = run_command(
            "hcloud",
            &["server".into(), "list".into(), "-o".into(), "json".into()],
            "install the Hetzner Cloud CLI (hcloud)",
        )?;
        let value: Value =
            serde_json::from_str(&output).context("hcloud server list returned invalid JSON")?;
        Ok(parse_hetzner_servers(&value, &address, user))
    }
}

pub(crate) fn parse_hetzner_servers(
    value: &Value,
    address: &str,
    user: Option<String>,
) -> Vec<DiscoveredHost> {
    let mut hosts = Vec::new();
    let Some(servers) = value.as_array() else {
        return hosts;
    };
    for srv in servers {
        let Some(name) = srv.get("name").and_then(Value::as_str) else {
            continue;
        };
        let id = srv
            .get("id")
            .map(|v| v.to_string())
            .unwrap_or_else(|| name.to_string());
        let public = srv.pointer("/public_net/ipv4/ip").and_then(Value::as_str);
        let private = srv.pointer("/private_net/0/ip").and_then(Value::as_str);
        let host = match address {
            "private" => private.or(public),
            _ => public.or(private),
        };
        let Some(host_addr) = host else { continue };
        let mut tags = vec!["hetzner".to_string()];
        if let Some(dc) = srv.pointer("/datacenter/name").and_then(Value::as_str) {
            tags.push(dc.to_string());
        }
        if let Some(labels) = srv.get("labels").and_then(Value::as_object) {
            for (k, v) in labels {
                if let Some(vs) = v.as_str() {
                    tags.push(format!("{k}:{vs}"));
                }
            }
        }
        hosts.push(DiscoveredHost {
            external_id: id,
            name: name.to_string(),
            host: host_addr.to_string(),
            user: user.clone(),
            tags,
            ..Default::default()
        });
    }
    hosts
}

impl InventoryProvider for DigitalOceanProvider {
    fn fetch(&self, source: &Source) -> Result<Vec<DiscoveredHost>> {
        let user = config_str(&source.config, "user");
        let address = config_str(&source.config, "address").unwrap_or_else(|| "public".into());
        let output = run_command(
            "doctl",
            &[
                "compute".into(),
                "droplet".into(),
                "list".into(),
                "--output".into(),
                "json".into(),
            ],
            "install the DigitalOcean CLI (doctl)",
        )?;
        let value: Value =
            serde_json::from_str(&output).context("doctl droplet list returned invalid JSON")?;
        Ok(parse_do_droplets(&value, &address, user))
    }
}

pub(crate) fn parse_do_droplets(
    value: &Value,
    address: &str,
    user: Option<String>,
) -> Vec<DiscoveredHost> {
    let mut hosts = Vec::new();
    let Some(droplets) = value.as_array() else {
        return hosts;
    };
    for d in droplets {
        let Some(name) = d.get("name").and_then(Value::as_str) else {
            continue;
        };
        let id = d
            .get("id")
            .map(|v| v.to_string())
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
        let mut tags = vec!["digitalocean".to_string()];
        if let Some(region) = d.pointer("/region/slug").and_then(Value::as_str) {
            tags.push(region.to_string());
        }
        if let Some(arr) = d.get("tags").and_then(Value::as_array) {
            for t in arr.iter().filter_map(Value::as_str) {
                tags.push(t.to_string());
            }
        }
        hosts.push(DiscoveredHost {
            external_id: id,
            name: name.to_string(),
            host: host_addr.to_string(),
            user: user.clone(),
            tags,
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

        let k8s = json!({
            "items": [{
                "metadata": { "name": "node-1", "uid": "u-1", "labels": { "node-role.kubernetes.io/worker": "" } },
                "status": { "addresses": [{ "type": "InternalIP", "address": "10.240.0.5" }] }
            }]
        });
        let k8s_hosts = parse_k8s_nodes(&k8s, "internal", None);
        assert_eq!(k8s_hosts.len(), 1);
        assert_eq!(k8s_hosts[0].host, "10.240.0.5");
        assert!(k8s_hosts[0].tags.contains(&"role:worker".to_string()));

        let az = json!([{
            "id": "/sub/1/vm/db1",
            "name": "db-az-1",
            "powerState": "VM running",
            "privateIps": "10.1.0.4",
            "location": "westeurope",
            "resourceGroup": "rg-prod"
        }]);
        let az_hosts = parse_azure_vms(&az, "private", None);
        assert_eq!(az_hosts.len(), 1);
        assert_eq!(az_hosts[0].name, "db-az-1");

        let hz = json!([{
            "id": 42,
            "name": "app-hz",
            "public_net": { "ipv4": { "ip": "95.216.1.2" } },
            "datacenter": { "name": "fsn1-dc14" }
        }]);
        let hz_hosts = parse_hetzner_servers(&hz, "public", None);
        assert_eq!(hz_hosts.len(), 1);
        assert_eq!(hz_hosts[0].host, "95.216.1.2");

        let do_json = json!([{
            "id": 99,
            "name": "worker-do",
            "region": { "slug": "fra1" },
            "tags": ["prod"],
            "networks": { "v4": [{ "type": "public", "ip_address": "164.90.1.2" }] }
        }]);
        let do_hosts = parse_do_droplets(&do_json, "public", None);
        assert_eq!(do_hosts.len(), 1);
        assert_eq!(do_hosts[0].host, "164.90.1.2");
    }
}
