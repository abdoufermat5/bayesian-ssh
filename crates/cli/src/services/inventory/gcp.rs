use super::{InventoryProvider, config_bool, config_str, run_command};
use crate::models::{DiscoveredHost, ProviderMeta, Source};
use anyhow::{Context, Result, anyhow};
use serde_json::Value;
use tracing::warn;

pub struct GcpProvider;

impl InventoryProvider for GcpProvider {
    fn fetch(&self, source: &Source) -> Result<Vec<DiscoveredHost>> {
        let project = config_str(&source.config, "project")
            .ok_or_else(|| anyhow!("gcp source '{}' has no project configured", source.name))?;
        let address = config_str(&source.config, "address").unwrap_or_else(|| "internal".into());
        if !matches!(address.as_str(), "internal" | "external") {
            return Err(anyhow!(
                "gcp source '{}' has invalid address '{}' (expected internal or external)",
                source.name,
                address
            ));
        }
        let user = config_str(&source.config, "user");
        let enable_iap = config_bool(&source.config, "enable_iap");
        let has_explicit_bastion = config_str(&source.config, "bastion").is_some();

        let output = run_command(
            "gcloud",
            &[
                "compute".to_string(),
                "instances".to_string(),
                "list".to_string(),
                "--project".to_string(),
                project.clone(),
                "--format=json".to_string(),
                "--filter=status=RUNNING".to_string(),
            ],
            "install the Google Cloud CLI",
        )?;
        let value: Value =
            serde_json::from_str(&output).context("gcloud instances list returned invalid JSON")?;
        let (hosts, skipped) = parse_instances(
            &value,
            &project,
            &address,
            user,
            enable_iap && !has_explicit_bastion,
        );
        if skipped > 0 {
            warn!(
                "Skipped {} GCP instance(s) without a usable address",
                skipped
            );
        }
        Ok(hosts)
    }
}

fn find_instance_ip<'a>(instance: &'a Value, address: &str) -> Option<&'a str> {
    let interfaces = instance
        .get("networkInterfaces")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    for iface in interfaces {
        let ip = match address {
            "external" => iface
                .get("accessConfigs")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .find_map(|cfg| {
                    cfg.get("natIP")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                }),
            _ => iface
                .get("networkIP")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty()),
        };
        if ip.is_some() {
            return ip;
        }
    }
    None
}

fn parse_instances(
    value: &Value,
    project: &str,
    address: &str,
    user: Option<String>,
    set_iap_bastion: bool,
) -> (Vec<DiscoveredHost>, usize) {
    let mut hosts = Vec::new();
    let mut skipped = 0;
    let instances = value
        .as_array()
        .map(|instances| instances.as_slice())
        .unwrap_or(&[]);

    for instance in instances {
        let Some(id) = instance.get("id").and_then(|id| id.as_str()) else {
            continue;
        };
        let Some(name) = instance.get("name").and_then(|name| name.as_str()) else {
            continue;
        };

        let Some(host) = find_instance_ip(instance, address) else {
            skipped += 1;
            continue;
        };

        let mut tags: Vec<String> = instance
            .get("labels")
            .and_then(|labels| labels.as_object())
            .map(|labels| {
                labels
                    .iter()
                    .map(|(key, value)| {
                        format!(
                            "{}={}",
                            key.to_lowercase(),
                            value.as_str().unwrap_or_default().to_lowercase()
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        tags.sort();
        tags.push("gcp".to_string());

        let zone = instance
            .get("zone")
            .and_then(|zone| zone.as_str())
            .and_then(|zone| zone.rsplit('/').next())
            .filter(|segment| !segment.is_empty())
            .map(str::to_owned);
        if let Some(ref z) = zone {
            tags.push(z.clone());
        }

        let bastion = if set_iap_bastion {
            zone.as_deref().map(|z| format!("iap://{project}/{z}"))
        } else {
            None
        };
        let status = instance
            .get("status")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);

        hosts.push(DiscoveredHost {
            external_id: id.to_string(),
            name: name.to_string(),
            host: host.to_string(),
            user: user.clone(),
            port: None,
            key_path: None,
            tags,
            bastion,
            provider_meta: Some(ProviderMeta {
                provider: Some("gcp".to_string()),
                cluster: Some(project.to_string()),
                node: zone,
                resource_kind: Some("gce".to_string()),
                resource_id: Some(id.to_string()),
                status,
                ..Default::default()
            }),
            ..Default::default()
        });
    }

    (hosts, skipped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_internal_and_external_addresses_across_all_interfaces() {
        let value = json!([{
            "id": "123",
            "name": "web",
            "status": "RUNNING",
            "zone": "projects/demo/zones/europe-west1-b",
            "labels": { "Env": "Prod" },
            "networkInterfaces": [
                { "networkIP": "", "accessConfigs": [] },
                {
                    "networkIP": "10.0.0.9",
                    "accessConfigs": [{ "natIP": "34.1.2.3" }]
                }
            ]
        }]);

        let (internal, skipped) = parse_instances(&value, "demo", "internal", None, true);
        assert_eq!(skipped, 0);
        assert_eq!(internal[0].host, "10.0.0.9");
        assert_eq!(internal[0].external_id, "123");
        assert_eq!(internal[0].name, "web");
        assert_eq!(
            internal[0].bastion.as_deref(),
            Some("iap://demo/europe-west1-b")
        );
        assert_eq!(internal[0].tags, ["env=prod", "gcp", "europe-west1-b"]);
        let meta = internal[0].provider_meta.as_ref().expect("provider_meta");
        assert_eq!(meta.provider.as_deref(), Some("gcp"));
        assert_eq!(meta.cluster.as_deref(), Some("demo"));
        assert_eq!(meta.node.as_deref(), Some("europe-west1-b"));
        assert_eq!(meta.resource_kind.as_deref(), Some("gce"));
        assert_eq!(meta.resource_id.as_deref(), Some("123"));
        assert_eq!(meta.status.as_deref(), Some("running"));

        let (external, _) = parse_instances(&value, "demo", "external", None, false);
        assert_eq!(external[0].host, "34.1.2.3");
        assert_eq!(external[0].bastion, None);
    }
}
