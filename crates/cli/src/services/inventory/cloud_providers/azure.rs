use super::AzureProvider;
use crate::models::{DiscoveredHost, ProviderMeta, Source};
use crate::services::inventory::{InventoryProvider, config_str, run_command};
use anyhow::{Context, Result};
use serde_json::Value;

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
