use super::CommandError;
use super::open_db_and_config;
use bayesian_ssh::database::SourceSummary;
use bayesian_ssh::models::{Source, SourceKind};
use bayesian_ssh::services::inventory::{provider_for, sync};
use chrono::Utc;
use serde_json::{Map, Value};
use std::collections::HashSet;

fn non_empty_str<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Validate and normalize source creation inputs so GUI parity matches CLI
/// (`crates/cli/src/cli/commands/source.rs` and `cloud_providers.rs`).
pub(crate) fn validate_source_input(
    name: &str,
    kind_raw: &str,
    config: Value,
) -> Result<(String, SourceKind, Value), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Source name cannot be empty.".to_string());
    }

    let kind: SourceKind = kind_raw.trim().parse()?;
    if kind == SourceKind::Team {
        return Err(
            "Team sources are created by `bssh teams create` or `bssh teams join`.".to_string(),
        );
    }

    let map = match config {
        Value::Null => Map::new(),
        Value::Object(map) => map,
        _ => return Err("Source configuration must be a JSON object.".to_string()),
    };

    let address = non_empty_str(&map, "address");
    match kind {
        SourceKind::SshConfig | SourceKind::Tailscale => {}
        SourceKind::Ansible => {
            if non_empty_str(&map, "inventory").is_none() {
                return Err("Inventory path is required for an Ansible source.".to_string());
            }
        }
        SourceKind::Aws => {
            let has_regions = map
                .get("regions")
                .and_then(Value::as_array)
                .is_some_and(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .any(|r| !r.trim().is_empty())
                });
            if !has_regions {
                return Err("At least one region is required for an AWS source.".to_string());
            }
            if let Some(addr) = address
                && !matches!(addr, "private" | "public" | "dns")
            {
                return Err(format!(
                    "Invalid AWS address '{}': expected private, public, or dns.",
                    addr
                ));
            }
        }
        SourceKind::Gcp => {
            if non_empty_str(&map, "project").is_none() {
                return Err("Project is required for a Google Cloud source.".to_string());
            }
            if let Some(addr) = address
                && !matches!(addr, "internal" | "external")
            {
                return Err(format!(
                    "Invalid GCP address '{}': expected internal or external.",
                    addr
                ));
            }
        }
        SourceKind::Terraform => {
            if let Some(addr) = address
                && !matches!(addr, "private" | "public")
            {
                return Err(format!(
                    "Invalid Terraform address '{}': expected private or public.",
                    addr
                ));
            }
        }
        SourceKind::Kubernetes => {
            if let Some(addr) = address
                && !matches!(addr, "internal" | "external" | "public")
            {
                return Err(format!(
                    "Invalid Kubernetes address '{}': expected internal or external.",
                    addr
                ));
            }
        }
        SourceKind::Azure | SourceKind::Hetzner | SourceKind::DigitalOcean => {
            if let Some(addr) = address
                && !matches!(addr, "private" | "public")
            {
                return Err(format!(
                    "Invalid {} address '{}': expected private or public.",
                    kind, addr
                ));
            }
        }
        SourceKind::Team => unreachable!("rejected above"),
    }

    Ok((name.to_string(), kind, Value::Object(map)))
}

#[tauri::command]
pub async fn list_sources() -> Result<Vec<SourceSummary>, CommandError> {
    tokio::task::spawn_blocking(|| {
        let (db, _) = open_db_and_config()?;
        db.list_sources().map_err(CommandError::from)
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))?
}

#[tauri::command]
pub async fn add_source(
    name: String,
    kind: String,
    config: serde_json::Value,
) -> Result<Source, CommandError> {
    tokio::task::spawn_blocking(move || {
        let (db, _) = open_db_and_config()?;
        let (name, kind, config) = validate_source_input(&name, &kind, config)?;
        if db.source(&name)?.is_some() {
            return Err(format!("A source named '{}' already exists.", name).into());
        }

        let source = Source::new(name, kind, config);
        db.add_source(&source)?;
        Ok(source)
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))?
}

#[tauri::command]
pub async fn remove_source(name: String, delete_hosts: bool) -> Result<(), CommandError> {
    tokio::task::spawn_blocking(move || {
        let (db, _) = open_db_and_config()?;
        let source = db
            .source(&name)?
            .ok_or_else(|| format!("Source '{}' not found.", name))?;
        db.remove_source(source.id, delete_hosts)
            .map_err(CommandError::from)
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))?
}

#[tauri::command]
pub async fn sync_source(name: String, dry_run: bool) -> Result<sync::SyncReport, CommandError> {
    tokio::task::spawn_blocking(move || {
        let (db, config) = open_db_and_config()?;
        let source = db
            .source(&name)?
            .ok_or_else(|| format!("Source '{}' not found.", name))?;

        let discovered = match provider_for(source.kind).fetch(&source) {
            Ok(hosts) => hosts,
            Err(error) => {
                let message = format!("{:#}", error);
                let _ = db.record_sync_result(source.id, Utc::now(), Some(&message));
                return Err(message.into());
            }
        };

        let existing = db.connections_for_source(source.id)?;
        let taken_names: HashSet<String> = db
            .list_connections(None, false)?
            .into_iter()
            .filter(|connection| connection.source_id != Some(source.id))
            .map(|connection| connection.name)
            .collect();

        let plan = sync::plan(&discovered, &existing, &taken_names, &source);
        if dry_run {
            return Ok(plan.report(true));
        }
        sync::apply(&db, &config, &source, plan, None).map_err(CommandError::from)
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))?
}

#[cfg(test)]
mod tests {
    use super::validate_source_input;
    use bayesian_ssh::models::SourceKind;
    use serde_json::json;

    #[test]
    fn accepts_all_five_new_cloud_and_infra_source_kinds() {
        let (name, kind, cfg) = validate_source_input(
            "tf-prod",
            "terraform",
            json!({ "path": "./terraform.tfstate", "address": "private", "user": "ubuntu" }),
        )
        .expect("terraform should be valid");
        assert_eq!(name, "tf-prod");
        assert_eq!(kind, SourceKind::Terraform);
        assert_eq!(cfg["path"], "./terraform.tfstate");

        let (_, kind, cfg) = validate_source_input(
            "eks-eu",
            "kubernetes",
            json!({ "profile": "prod-eu", "address": "internal", "bastion": "ssm://eu-west-1" }),
        )
        .expect("kubernetes should be valid");
        assert_eq!(kind, SourceKind::Kubernetes);
        assert_eq!(cfg["profile"], "prod-eu");

        let (_, kind, _) = validate_source_input("az-eu", "azure", json!({ "address": "private" }))
            .expect("azure should be valid");
        assert_eq!(kind, SourceKind::Azure);

        let (_, kind, _) =
            validate_source_input("hz-fsn", "hetzner", json!({ "address": "public" }))
                .expect("hetzner should be valid");
        assert_eq!(kind, SourceKind::Hetzner);

        let (_, kind, _) =
            validate_source_input("do-fra", "digitalocean", json!({ "address": "public" }))
                .expect("digitalocean should be valid");
        assert_eq!(kind, SourceKind::DigitalOcean);
    }

    #[test]
    fn accepts_cli_short_aliases_for_new_kinds() {
        assert_eq!(
            validate_source_input("a", "tf", json!({})).unwrap().1,
            SourceKind::Terraform
        );
        assert_eq!(
            validate_source_input("b", "k8s", json!({})).unwrap().1,
            SourceKind::Kubernetes
        );
        assert_eq!(
            validate_source_input("c", "hcloud", json!({})).unwrap().1,
            SourceKind::Hetzner
        );
        assert_eq!(
            validate_source_input("d", "do", json!({})).unwrap().1,
            SourceKind::DigitalOcean
        );
    }

    #[test]
    fn rejects_invalid_addresses_and_team_source_creation() {
        assert!(validate_source_input("tf-bad", "terraform", json!({ "address": "dns" })).is_err());
        assert!(
            validate_source_input("k8s-bad", "kubernetes", json!({ "address": "dns" })).is_err()
        );
        assert!(
            validate_source_input("az-bad", "azure", json!({ "address": "internal" })).is_err()
        );
        assert!(validate_source_input("hz-bad", "hetzner", json!({ "address": "dns" })).is_err());
        assert!(
            validate_source_input("do-bad", "digitalocean", json!({ "address": "external" }))
                .is_err()
        );
        assert!(validate_source_input("t", "team", json!({})).is_err());
        assert!(validate_source_input("   ", "azure", json!({})).is_err());
    }
}
