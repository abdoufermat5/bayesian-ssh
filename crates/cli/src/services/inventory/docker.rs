//! Docker / Podman container inventory provider powered by `bollard`, with
//! remote Docker-over-SSH discovery via `ssh <host> docker ps --format '{{json .}}'`.

use super::proxmox::block_on_sync;
use super::{InventoryProvider, config_bool, config_str, run_command};
use crate::models::{DiscoveredHost, ProviderMeta, Source};
use anyhow::{Context, Result, bail};
use bollard::query_parameters::ListContainersOptionsBuilder;
use bollard::{API_DEFAULT_VERSION, Docker};
use serde_json::Value;
use std::collections::HashMap;

const DEFAULT_TIMEOUT_SECS: u64 = 15;

/// Connection configuration for Docker / Podman discovery.
#[derive(Debug, Clone, Default)]
pub struct DockerConfig {
    /// Explicit socket path (`unix:///...`, `/run/user/1000/podman/podman.sock`, or `http://...`).
    pub socket: Option<String>,
    /// Optional remote SSH host recorded in discovered `docker://<ssh_host>/<container>` URIs.
    pub ssh_host: Option<String>,
    /// Include stopped/exited containers in inventory output.
    pub include_stopped: bool,
    /// Optional user override for exec sessions.
    pub default_user: Option<String>,
}

impl DockerConfig {
    pub fn from_source(source: &Source) -> Self {
        Self {
            socket: config_str(&source.config, "socket"),
            ssh_host: config_str(&source.config, "ssh_host"),
            include_stopped: config_bool(&source.config, "include_stopped"),
            default_user: config_str(&source.config, "default_user")
                .or_else(|| config_str(&source.config, "user")),
        }
    }
}

pub struct DockerProvider;

impl InventoryProvider for DockerProvider {
    fn fetch(&self, source: &Source) -> Result<Vec<DiscoveredHost>> {
        let cfg = DockerConfig::from_source(source);
        let has_socket = cfg.socket.as_deref().is_some_and(|s| !s.trim().is_empty());
        if !has_socket
            && let Some(ssh_host) = cfg
                .ssh_host
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            return fetch_via_ssh(ssh_host, cfg.include_stopped, cfg.default_user.as_deref());
        }
        block_on_sync(async move { fetch_async(&cfg).await })
    }
}

fn fetch_via_ssh(
    ssh_host: &str,
    include_stopped: bool,
    default_user: Option<&str>,
) -> Result<Vec<DiscoveredHost>> {
    let mut args = vec![
        "-o".to_string(),
        "BatchMode=yes".to_string(),
        "-o".to_string(),
        "ConnectTimeout=10".to_string(),
        "--".to_string(),
        ssh_host.to_string(),
        "docker".to_string(),
        "ps".to_string(),
    ];
    if include_stopped {
        args.push("--all".to_string());
    }
    args.push("--format".to_string());
    // Quote format string for the remote shell so the space inside `{{json .}}` is preserved.
    args.push("'{{json .}}'".to_string());

    let output = run_command("ssh", &args, "install OpenSSH client")?;
    Ok(parse_docker_ps_jsonl(&output, ssh_host, default_user))
}

/// Parse newline-delimited JSON objects emitted by `docker ps --format '{{json .}}'`.
pub fn parse_docker_ps_jsonl(
    output: &str,
    ssh_host: &str,
    default_user: Option<&str>,
) -> Vec<DiscoveredHost> {
    let mut hosts = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(obj) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let Some(id) = obj
            .get("ID")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let raw_name = obj
            .get("Names")
            .and_then(Value::as_str)
            .and_then(|s| s.split(',').next())
            .unwrap_or(id);
        let image = obj.get("Image").and_then(Value::as_str);
        let state = obj
            .get("State")
            .or_else(|| obj.get("Status"))
            .and_then(Value::as_str);
        let labels = parse_docker_ps_labels(obj.get("Labels").and_then(Value::as_str));
        hosts.push(container_to_discovered_host(
            id,
            raw_name,
            image,
            state,
            &labels,
            Some(ssh_host),
            default_user,
        ));
    }
    hosts
}

fn parse_docker_ps_labels(raw: Option<&str>) -> HashMap<String, String> {
    let mut labels = HashMap::new();
    let Some(raw) = raw else {
        return labels;
    };
    for pair in raw.split(',') {
        let entry = pair.trim();
        if entry.is_empty() {
            continue;
        }
        if let Some((k, v)) = entry.split_once('=') {
            labels.insert(k.trim().to_string(), v.trim().to_string());
        } else {
            labels.insert(entry.to_string(), String::new());
        }
    }
    labels
}

/// Connect to Docker or Podman using an explicit socket/URL or local auto-detection.
pub(crate) fn connect_docker(socket: Option<&str>, ssh_host: Option<&str>) -> Result<Docker> {
    if let Some(raw) = socket.map(str::trim).filter(|s| !s.is_empty()) {
        if raw.starts_with("http://") || raw.starts_with("tcp://") {
            return Docker::connect_with_http(raw, DEFAULT_TIMEOUT_SECS, API_DEFAULT_VERSION)
                .with_context(|| format!("failed to connect to Docker HTTP endpoint '{raw}'"));
        }
        return Docker::connect_with_socket(raw, DEFAULT_TIMEOUT_SECS, API_DEFAULT_VERSION)
            .with_context(|| format!("failed to connect to Docker/Podman socket '{raw}'"));
    }

    if let Some(host) = ssh_host.map(str::trim).filter(|s| !s.is_empty()) {
        bail!(
            "direct SSH Docker transport for '{host}' requires bollard's 'ssh' feature; \
             use DockerProvider::fetch() or configure 'socket'"
        );
    }

    #[cfg(unix)]
    {
        if let Ok(client) = Docker::connect_with_podman_defaults() {
            return Ok(client);
        }
    }

    Docker::connect_with_local_defaults()
        .context("failed to connect to local Docker or Podman socket")
}

async fn fetch_async(cfg: &DockerConfig) -> Result<Vec<DiscoveredHost>> {
    let docker = connect_docker(cfg.socket.as_deref(), cfg.ssh_host.as_deref())?;
    let options = ListContainersOptionsBuilder::default()
        .all(cfg.include_stopped)
        .build();
    let containers = docker
        .list_containers(Some(options))
        .await
        .context("failed to list containers")?;

    let mut hosts = Vec::with_capacity(containers.len());
    for summary in containers {
        let id = summary.id.unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        let name = summary
            .names
            .as_ref()
            .and_then(|names| names.first())
            .map(|n| n.as_str())
            .unwrap_or(id.as_str());
        let state = summary.state.as_ref().map(|s| s.to_string());
        let labels = summary.labels.unwrap_or_default();
        hosts.push(container_to_discovered_host(
            &id,
            name,
            summary.image.as_deref(),
            state.as_deref(),
            &labels,
            cfg.ssh_host.as_deref(),
            cfg.default_user.as_deref(),
        ));
    }

    Ok(hosts)
}

/// Pure helper mapping Docker/Podman container metadata into a [`DiscoveredHost`].
pub fn container_to_discovered_host(
    container_id: &str,
    raw_name: &str,
    image: Option<&str>,
    state: Option<&str>,
    labels: &HashMap<String, String>,
    ssh_host: Option<&str>,
    default_user: Option<&str>,
) -> DiscoveredHost {
    let short_id = short_container_id(container_id);
    let trimmed_name = raw_name.trim().trim_start_matches('/');
    let display_name = if trimmed_name.is_empty() {
        short_id.to_string()
    } else {
        trimmed_name.to_string()
    };

    let clean_ssh_host = ssh_host
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let host_uri = match &clean_ssh_host {
        Some(remote) => format!("docker://{remote}/{display_name}"),
        None => format!("docker://{display_name}"),
    };

    let mut tags = vec!["docker".to_string()];
    if let Some(img) = image.map(str::trim).filter(|s| !s.is_empty()) {
        tags.push(format!("image:{img}"));
    }
    let normalized_state = state
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    if let Some(ref st) = normalized_state {
        tags.push(format!("state:{st}"));
    }
    let mut label_pairs: Vec<(&String, &String)> = labels.iter().collect();
    label_pairs.sort_by_key(|(k, _)| *k);
    for (k, v) in label_pairs {
        if !k.trim().is_empty() {
            if v.trim().is_empty() {
                tags.push(format!("label:{k}"));
            } else {
                tags.push(format!("label:{k}={v}"));
            }
        }
    }

    DiscoveredHost {
        external_id: container_id.to_string(),
        name: display_name,
        host: host_uri.clone(),
        user: default_user.map(str::to_owned),
        tags,
        console_uri: Some(host_uri),
        provider_meta: Some(ProviderMeta {
            provider: Some("docker".to_string()),
            node: clean_ssh_host.clone(),
            node_host: clean_ssh_host,
            resource_kind: Some("container".to_string()),
            resource_id: Some(short_id.to_string()),
            status: normalized_state,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn short_container_id(id: &str) -> &str {
    if id.len() > 12 { &id[..12] } else { id }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::SourceKind;

    #[test]
    fn maps_local_container_to_discovered_host() {
        let mut labels = HashMap::new();
        labels.insert("com.example.role".to_string(), "api".to_string());
        labels.insert("env".to_string(), "prod".to_string());

        let host = container_to_discovered_host(
            "abcdef0123456789abcdef",
            "/billing-api",
            Some("ghcr.io/acme/billing:v2"),
            Some("running"),
            &labels,
            None,
            Some("app"),
        );

        assert_eq!(host.external_id, "abcdef0123456789abcdef");
        assert_eq!(host.name, "billing-api");
        assert_eq!(host.host, "docker://billing-api");
        assert_eq!(host.console_uri.as_deref(), Some("docker://billing-api"));
        assert_eq!(host.user.as_deref(), Some("app"));
        assert_eq!(
            host.tags,
            vec![
                "docker",
                "image:ghcr.io/acme/billing:v2",
                "state:running",
                "label:com.example.role=api",
                "label:env=prod",
            ]
        );
        let meta = host.provider_meta.expect("provider_meta");
        assert_eq!(meta.provider.as_deref(), Some("docker"));
        assert_eq!(meta.resource_kind.as_deref(), Some("container"));
        assert_eq!(meta.resource_id.as_deref(), Some("abcdef012345"));
        assert_eq!(meta.status.as_deref(), Some("running"));
        assert_eq!(meta.node, None);
    }

    #[test]
    fn maps_remote_ssh_container_and_empty_name_fallback() {
        let host = container_to_discovered_host(
            "0123456789abcdef9999",
            "/",
            Some("alpine:3.20"),
            Some("exited"),
            &HashMap::new(),
            Some("prod-node-1"),
            None,
        );

        assert_eq!(host.name, "0123456789ab");
        assert_eq!(host.host, "docker://prod-node-1/0123456789ab");
        assert_eq!(
            host.console_uri.as_deref(),
            Some("docker://prod-node-1/0123456789ab")
        );
        assert!(host.tags.contains(&"docker".to_string()));
        assert!(host.tags.contains(&"state:exited".to_string()));
        let meta = host.provider_meta.expect("provider_meta");
        assert_eq!(meta.node.as_deref(), Some("prod-node-1"));
        assert_eq!(meta.node_host.as_deref(), Some("prod-node-1"));
    }

    #[test]
    fn parses_docker_ps_jsonl_over_ssh() {
        let jsonl = "\
{\"ID\":\"a1b2c3d4e5f67890\",\"Names\":\"api-1\",\"Image\":\"nginx:1.27\",\"State\":\"running\",\"Labels\":\"env=prod,role=edge\"}\n\
not-json\n\
{\"ID\":\"ffeeddccbbaa1122\",\"Names\":\"worker\",\"Image\":\"python:3.12\",\"State\":\"exited\",\"Labels\":\"\"}\n";
        let hosts = parse_docker_ps_jsonl(jsonl, "docker-box.local", Some("root"));
        assert_eq!(hosts.len(), 2);
        assert_eq!(hosts[0].host, "docker://docker-box.local/api-1");
        assert_eq!(
            hosts[0].console_uri.as_deref(),
            Some("docker://docker-box.local/api-1")
        );
        assert_eq!(hosts[0].user.as_deref(), Some("root"));
        assert!(hosts[0].tags.contains(&"label:env=prod".to_string()));
        assert_eq!(
            hosts[0]
                .provider_meta
                .as_ref()
                .and_then(|m| m.node.as_deref()),
            Some("docker-box.local")
        );
        assert_eq!(
            hosts[1]
                .provider_meta
                .as_ref()
                .and_then(|m| m.status.as_deref()),
            Some("exited")
        );
    }

    #[test]
    fn docker_config_reads_source_fields() {
        let src = Source::new(
            "podman-local".to_string(),
            SourceKind::Docker,
            serde_json::json!({
                "socket": "/run/user/1000/podman/podman.sock",
                "include_stopped": true,
                "user": "root"
            }),
        );
        let cfg = DockerConfig::from_source(&src);
        assert_eq!(
            cfg.socket.as_deref(),
            Some("/run/user/1000/podman/podman.sock")
        );
        assert!(cfg.include_stopped);
        assert_eq!(cfg.default_user.as_deref(), Some("root"));
    }
}
