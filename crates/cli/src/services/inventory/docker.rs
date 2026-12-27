//! Docker / Podman container inventory provider powered by `bollard`.
//!
//! Discovers running (or all, when `include_stopped: true`) containers over a
//! local Unix socket (Docker `/var/run/docker.sock` or rootless/system Podman
//! socket), explicit `socket` path, or HTTP/TCP Docker endpoint.

use super::proxmox::block_on_sync;
use super::{InventoryProvider, config_bool, config_str};
use crate::models::{DiscoveredHost, Source};
use anyhow::{Context, Result, bail};
use bollard::query_parameters::ListContainersOptionsBuilder;
use bollard::{API_DEFAULT_VERSION, Docker};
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
        block_on_sync(async move { fetch_async(&cfg).await })
    }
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
             forward the remote socket locally and configure 'socket'"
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
    let trimmed_name = raw_name.trim().trim_start_matches('/');
    let display_name = if trimmed_name.is_empty() {
        short_container_id(container_id).to_string()
    } else {
        trimmed_name.to_string()
    };

    let host_uri = match ssh_host.map(str::trim).filter(|s| !s.is_empty()) {
        Some(remote) => format!("docker://{remote}/{display_name}"),
        None => format!("docker://{display_name}"),
    };

    let mut tags = vec!["docker".to_string()];
    if let Some(img) = image.map(str::trim).filter(|s| !s.is_empty()) {
        tags.push(format!("image:{img}"));
    }
    if let Some(st) = state.map(str::trim).filter(|s| !s.is_empty()) {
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
        host: host_uri,
        user: default_user.map(str::to_owned),
        tags,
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
        assert!(host.tags.contains(&"docker".to_string()));
        assert!(host.tags.contains(&"state:exited".to_string()));
    }

    #[test]
    fn docker_config_reads_source_fields() {
        let src = Source::new(
            "podman-local".to_string(),
            SourceKind::SshConfig,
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
