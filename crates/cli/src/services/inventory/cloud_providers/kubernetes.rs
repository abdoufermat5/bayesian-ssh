use super::KubernetesProvider;
use crate::models::{DiscoveredHost, ProviderMeta, Source};
use crate::services::inventory::{InventoryProvider, config_str, run_command};
use anyhow::{Context, Result, bail};
use serde_json::Value;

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
