use super::{InventoryProvider, config_str, config_strings, run_command};
use crate::models::{DiscoveredHost, ProviderMeta, Source};
use anyhow::{Context, Result, anyhow};
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};
use tracing::warn;

const MAX_CONCURRENT_REGIONS: usize = 8;

pub struct AwsProvider;

fn fetch_region(
    region: &str,
    profile: Option<&str>,
    address: &str,
    user: Option<&str>,
    enable_ssm_console: bool,
) -> Result<(Vec<DiscoveredHost>, usize)> {
    let mut args = vec![
        "ec2".to_string(),
        "describe-instances".to_string(),
        "--region".to_string(),
        region.to_string(),
        "--output".to_string(),
        "json".to_string(),
        "--filters".to_string(),
        "Name=instance-state-name,Values=running".to_string(),
    ];
    if let Some(profile) = profile {
        args.push("--profile".to_string());
        args.push(profile.to_string());
    }

    let output = run_command("aws", &args, "install the AWS CLI")?;
    let value: Value =
        serde_json::from_str(&output).context("aws describe-instances returned invalid JSON")?;
    Ok(parse_instances(
        &value,
        address,
        user.map(str::to_owned),
        region,
        profile,
        enable_ssm_console,
    ))
}

impl InventoryProvider for AwsProvider {
    fn fetch(&self, source: &Source) -> Result<Vec<DiscoveredHost>> {
        let profile = config_str(&source.config, "profile");
        let regions = resolve_regions(source, profile.as_deref())?;
        let address = config_str(&source.config, "address").unwrap_or_else(|| "private".into());
        if !matches!(address.as_str(), "private" | "public" | "dns") {
            return Err(anyhow!(
                "aws source '{}' has invalid address '{}' (expected private, public or dns)",
                source.name,
                address
            ));
        }
        let user = config_str(&source.config, "user");
        let enable_ssm_console = source
            .config
            .get("enable_ssm_console")
            .and_then(Value::as_bool)
            .unwrap_or(true);

        let mut hosts = Vec::new();
        let mut skipped = 0;

        if regions.len() <= 1 {
            for region in &regions {
                let (mut region_hosts, region_skipped) = fetch_region(
                    region,
                    profile.as_deref(),
                    &address,
                    user.as_deref(),
                    enable_ssm_console,
                )?;
                hosts.append(&mut region_hosts);
                skipped += region_skipped;
            }
        } else {
            let next_idx = AtomicUsize::new(0);
            let results = std::sync::Mutex::new(Vec::with_capacity(regions.len()));
            let workers = regions.len().min(MAX_CONCURRENT_REGIONS);
            let regions_ref = &regions;
            let profile_ref = profile.as_deref();
            let address_ref = address.as_str();
            let user_ref = user.as_deref();

            std::thread::scope(|scope| {
                for _ in 0..workers {
                    scope.spawn(|| {
                        loop {
                            let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                            if idx >= regions_ref.len() {
                                break;
                            }
                            let res = fetch_region(
                                &regions_ref[idx],
                                profile_ref,
                                address_ref,
                                user_ref,
                                enable_ssm_console,
                            );
                            if let Ok(mut guard) = results.lock() {
                                guard.push((idx, res));
                            }
                        }
                    });
                }
            });

            let mut collected = results.into_inner().unwrap_or_default();
            collected.sort_by_key(|(idx, _)| *idx);
            for (_, res) in collected {
                let (mut region_hosts, region_skipped) = res?;
                hosts.append(&mut region_hosts);
                skipped += region_skipped;
            }
        }

        if skipped > 0 {
            warn!(
                "Skipped {} AWS instance(s) without a usable address",
                skipped
            );
        }
        Ok(hosts)
    }
}

fn resolve_regions(source: &Source, profile: Option<&str>) -> Result<Vec<String>> {
    let regions = config_strings(&source.config, "regions");
    if !regions.is_empty() {
        return Ok(regions);
    }

    for var in ["AWS_REGION", "AWS_DEFAULT_REGION"] {
        if let Ok(value) = std::env::var(var) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return Ok(vec![trimmed.to_string()]);
            }
        }
    }

    let mut args = vec![
        "configure".to_string(),
        "get".to_string(),
        "region".to_string(),
    ];
    if let Some(profile) = profile {
        args.push("--profile".to_string());
        args.push(profile.to_string());
    }
    if let Ok(output) = run_command("aws", &args, "install the AWS CLI") {
        let trimmed = output.trim();
        if !trimmed.is_empty() {
            return Ok(vec![trimmed.to_string()]);
        }
    }

    Err(anyhow!(
        "aws source '{}' has no regions configured (set 'regions', AWS_REGION, or AWS_DEFAULT_REGION)",
        source.name
    ))
}

fn parse_instances(
    value: &Value,
    address: &str,
    user: Option<String>,
    region: &str,
    profile: Option<&str>,
    enable_ssm_console: bool,
) -> (Vec<DiscoveredHost>, usize) {
    let mut hosts = Vec::new();
    let mut skipped = 0;
    let reservations = value
        .get("Reservations")
        .and_then(|reservations| reservations.as_array())
        .map(|reservations| reservations.as_slice())
        .unwrap_or(&[]);

    for instance in reservations.iter().flat_map(|reservation| {
        reservation
            .get("Instances")
            .and_then(|instances| instances.as_array())
            .map(|instances| instances.as_slice())
            .unwrap_or(&[])
    }) {
        let Some(instance_id) = instance.get("InstanceId").and_then(|id| id.as_str()) else {
            continue;
        };

        let ssm_uri = enable_ssm_console.then(|| format!("ssm://{region}/{instance_id}"));
        let address_value = match address {
            "public" => instance.get("PublicIpAddress"),
            "dns" => instance.get("PublicDnsName"),
            _ => instance.get("PrivateIpAddress"),
        }
        .and_then(|value| value.as_str())
        .filter(|value| !value.is_empty());

        let host = match (address_value, ssm_uri.as_deref()) {
            (Some(addr), _) => addr.to_string(),
            (None, Some(uri)) => uri.to_string(),
            (None, None) => {
                skipped += 1;
                continue;
            }
        };

        let mut name = None;
        let mut tags = Vec::new();
        if let Some(instance_tags) = instance.get("Tags").and_then(|tags| tags.as_array()) {
            for tag in instance_tags {
                let key = tag
                    .get("Key")
                    .and_then(|key| key.as_str())
                    .unwrap_or_default();
                let value = tag
                    .get("Value")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default();
                if key == "Name" {
                    name = Some(value.to_string());
                } else if !key.is_empty() {
                    tags.push(format!("{}={}", key.to_lowercase(), value.to_lowercase()));
                }
            }
        }
        tags.push("aws".to_string());
        tags.push(region.to_string());

        let az = instance
            .pointer("/Placement/AvailabilityZone")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let status = instance
            .pointer("/State/Name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("running")
            .to_ascii_lowercase();

        hosts.push(DiscoveredHost {
            external_id: instance_id.to_string(),
            name: name
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| instance_id.to_string()),
            host,
            user: user.clone(),
            port: None,
            key_path: None,
            tags,
            console_uri: ssm_uri,
            provider_meta: Some(ProviderMeta {
                provider: Some("aws".to_string()),
                cluster: profile.map(str::to_owned),
                node: az.or_else(|| Some(region.to_string())),
                resource_kind: Some("ec2".to_string()),
                resource_id: Some(instance_id.to_string()),
                status: Some(status),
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
    fn parses_name_tag_and_skips_instances_without_private_ip_when_ssm_disabled() {
        let value = json!({
            "Reservations": [{
                "Instances": [
                    {
                        "InstanceId": "i-123",
                        "PrivateIpAddress": "10.0.0.7",
                        "Placement": { "AvailabilityZone": "eu-west-1a" },
                        "Tags": [
                            { "Key": "Name", "Value": "web" },
                            { "Key": "Env", "Value": "Prod" }
                        ]
                    },
                    { "InstanceId": "i-456", "Tags": [] }
                ]
            }]
        });

        let (hosts, skipped) = parse_instances(
            &value,
            "private",
            Some("ec2-user".into()),
            "eu-west-1",
            Some("prod"),
            false,
        );
        assert_eq!(skipped, 1);
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].external_id, "i-123");
        assert_eq!(hosts[0].name, "web");
        assert_eq!(hosts[0].host, "10.0.0.7");
        assert_eq!(hosts[0].user.as_deref(), Some("ec2-user"));
        assert_eq!(hosts[0].console_uri, None);
        assert_eq!(hosts[0].tags, ["env=prod", "aws", "eu-west-1"]);
        let meta = hosts[0].provider_meta.as_ref().expect("provider_meta");
        assert_eq!(meta.provider.as_deref(), Some("aws"));
        assert_eq!(meta.cluster.as_deref(), Some("prod"));
        assert_eq!(meta.node.as_deref(), Some("eu-west-1a"));
        assert_eq!(meta.resource_kind.as_deref(), Some("ec2"));
        assert_eq!(meta.resource_id.as_deref(), Some("i-123"));
        assert_eq!(meta.status.as_deref(), Some("running"));
    }

    #[test]
    fn emits_ssm_fallback_host_when_instance_has_no_ip() {
        let value = json!({
            "Reservations": [{
                "Instances": [{
                    "InstanceId": "i-private",
                    "Tags": [{ "Key": "Name", "Value": "bastionless" }]
                }]
            }]
        });

        let (hosts, skipped) = parse_instances(&value, "private", None, "us-east-1", None, true);
        assert_eq!(skipped, 0);
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].host, "ssm://us-east-1/i-private");
        assert_eq!(
            hosts[0].console_uri.as_deref(),
            Some("ssm://us-east-1/i-private")
        );
        assert_eq!(
            hosts[0]
                .provider_meta
                .as_ref()
                .and_then(|m| m.node.as_deref()),
            Some("us-east-1")
        );
    }
}
