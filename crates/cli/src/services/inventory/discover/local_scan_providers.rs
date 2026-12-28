use super::local_scan::{has_kind, non_empty_env};
use super::types::DetectedSource;
use crate::models::{Source, SourceKind};
use crate::services::inventory::config_str;
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

pub(super) fn discover_aws(
    home: Option<&Path>,
    existing: &[Source],
    path_bins: &impl Fn(&str) -> bool,
) -> Vec<DetectedSource> {
    let cli_available = path_bins("aws");
    let mut results = Vec::new();

    if let Some(home) = home {
        let config_path = home.join(".aws").join("config");
        if let Ok(content) = fs::read_to_string(&config_path) {
            for (profile, region) in parse_aws_profiles(&content) {
                let suggested_name = if profile == "default" {
                    "aws".into()
                } else {
                    format!("aws-{profile}")
                };
                let summary = match &region {
                    Some(region) => format!("AWS profile '{profile}' ({region})"),
                    None => format!("AWS profile '{profile}'"),
                };
                let mut detail = config_path.display().to_string();
                if !cli_available {
                    detail.push_str(" (`aws` CLI not found in PATH)");
                }
                let mut config = Map::new();
                config.insert("profile".into(), Value::String(profile.clone()));
                if let Some(region) = region {
                    config.insert("regions".into(), Value::Array(vec![Value::String(region)]));
                }
                let already_configured = existing.iter().any(|src| {
                    if src.kind != SourceKind::Aws {
                        return false;
                    }
                    let existing_profile =
                        config_str(&src.config, "profile").unwrap_or_else(|| "default".into());
                    existing_profile == profile
                });

                results.push(DetectedSource {
                    kind: SourceKind::Aws,
                    suggested_name,
                    summary,
                    detail,
                    config: Value::Object(config),
                    already_configured,
                    cli_available,
                });
            }
        }
    }

    if results.is_empty() && cli_available {
        results.push(DetectedSource {
            kind: SourceKind::Aws,
            suggested_name: "aws".into(),
            summary: "AWS CLI available".into(),
            detail: "Found `aws` in PATH".into(),
            config: Value::Object(Map::new()),
            already_configured: has_kind(existing, SourceKind::Aws),
            cli_available: true,
        });
    }

    results
}

pub(super) fn parse_aws_profiles(content: &str) -> Vec<(String, Option<String>)> {
    let mut profiles: Vec<(String, Option<String>)> = Vec::new();
    let mut current: Option<usize> = None;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if let Some(header) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let header = header.trim();
            let name = if header == "default" {
                Some("default".to_string())
            } else {
                header
                    .strip_prefix("profile ")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            };
            if let Some(name) = name {
                profiles.push((name, None));
                current = Some(profiles.len() - 1);
            } else {
                current = None;
            }
            continue;
        }
        if let Some(idx) = current
            && let Some((key, value)) = trimmed.split_once('=')
            && key.trim().eq_ignore_ascii_case("region")
        {
            let region = value.trim();
            if !region.is_empty() {
                profiles[idx].1 = Some(region.to_string());
            }
        }
    }

    profiles
}

pub(super) fn discover_gcp(
    home: Option<&Path>,
    existing: &[Source],
    env_lookup: &impl Fn(&str) -> Option<String>,
    path_bins: &impl Fn(&str) -> bool,
) -> Option<DetectedSource> {
    let cli_available = path_bins("gcloud");
    let config_dir = non_empty_env(env_lookup, "CLOUDSDK_CONFIG")
        .map(PathBuf::from)
        .or_else(|| home.map(|h| h.join(".config").join("gcloud")));

    if let Some(dir) = config_dir {
        let active = fs::read_to_string(dir.join("active_config"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "default".into());
        let cfg_path = dir.join("configurations").join(format!("config_{active}"));
        if let Ok(content) = fs::read_to_string(&cfg_path)
            && let Some((project, account)) = parse_gcloud_config(&content)
        {
            let mut detail = cfg_path.display().to_string();
            if let Some(account) = account {
                detail = format!("{detail} (account: {account})");
            }
            if !cli_available {
                detail.push_str(" (`gcloud` CLI not found in PATH)");
            }
            let mut config = Map::new();
            config.insert("project".into(), Value::String(project.clone()));
            let already_configured = existing.iter().any(|src| {
                src.kind == SourceKind::Gcp
                    && config_str(&src.config, "project").as_deref() == Some(project.as_str())
            });

            return Some(DetectedSource {
                kind: SourceKind::Gcp,
                suggested_name: format!("gcp-{project}"),
                summary: format!("GCP project '{project}'"),
                detail,
                config: Value::Object(config),
                already_configured,
                cli_available,
            });
        }
    }

    if cli_available {
        return Some(DetectedSource {
            kind: SourceKind::Gcp,
            suggested_name: "gcp".into(),
            summary: "GCP CLI available".into(),
            detail: "Found `gcloud` in PATH".into(),
            config: Value::Object(Map::new()),
            already_configured: has_kind(existing, SourceKind::Gcp),
            cli_available: true,
        });
    }

    None
}

pub(super) fn parse_gcloud_config(content: &str) -> Option<(String, Option<String>)> {
    let mut in_core = false;
    let mut project = None;
    let mut account = None;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if let Some(header) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            in_core = header.trim().eq_ignore_ascii_case("core");
            continue;
        }
        if in_core && let Some((key, value)) = trimmed.split_once('=') {
            let val = value.trim();
            if val.is_empty() {
                continue;
            }
            match key.trim().to_ascii_lowercase().as_str() {
                "project" => project = Some(val.to_string()),
                "account" => account = Some(val.to_string()),
                _ => {}
            }
        }
    }

    project.map(|p| (p, account))
}

pub(super) fn discover_azure(
    home: Option<&Path>,
    existing: &[Source],
    path_bins: &impl Fn(&str) -> bool,
) -> Option<DetectedSource> {
    let cli_available = path_bins("az");

    if let Some(home) = home {
        let profile_path = home.join(".azure").join("azureProfile.json");
        if let Ok(raw) = fs::read_to_string(&profile_path) {
            let cleaned = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
            if let Ok(json) = serde_json::from_str::<Value>(cleaned)
                && let Some(subs) = json.get("subscriptions").and_then(Value::as_array)
            {
                let chosen = subs
                    .iter()
                    .find(|s| s.get("isDefault").and_then(Value::as_bool) == Some(true))
                    .or_else(|| subs.first());
                if let Some(sub) = chosen
                    && let Some(id) = sub
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                {
                    let name = sub
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let summary = match name {
                        Some(name) => format!("Azure subscription '{name}'"),
                        None => format!("Azure subscription ({id})"),
                    };
                    let mut detail = profile_path.display().to_string();
                    if !cli_available {
                        detail.push_str(" (`az` CLI not found in PATH)");
                    }
                    let mut config = Map::new();
                    config.insert("subscription".into(), Value::String(id.to_string()));
                    let already_configured = existing.iter().any(|src| {
                        src.kind == SourceKind::Azure
                            && config_str(&src.config, "subscription").as_deref() == Some(id)
                    });

                    return Some(DetectedSource {
                        kind: SourceKind::Azure,
                        suggested_name: "azure".into(),
                        summary,
                        detail,
                        config: Value::Object(config),
                        already_configured,
                        cli_available,
                    });
                }
            }
        }
    }

    if cli_available {
        return Some(DetectedSource {
            kind: SourceKind::Azure,
            suggested_name: "azure".into(),
            summary: "Azure CLI available".into(),
            detail: "Found `az` in PATH".into(),
            config: Value::Object(Map::new()),
            already_configured: has_kind(existing, SourceKind::Azure),
            cli_available: true,
        });
    }

    None
}
