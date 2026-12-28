use super::local_scan::{has_kind, non_empty_env, parse_toml_string_key, trim_slash};
use super::types::DetectedSource;
use crate::models::{Source, SourceKind};
use crate::services::inventory::config_str;
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

pub(super) fn discover_kubernetes(
    home: Option<&Path>,
    existing: &[Source],
    env_lookup: &impl Fn(&str) -> Option<String>,
    path_bins: &impl Fn(&str) -> bool,
) -> Option<DetectedSource> {
    let cli_available = path_bins("kubectl");
    let kubeconfig_path = non_empty_env(env_lookup, "KUBECONFIG")
        .and_then(|val| std::env::split_paths(&val).find(|p| !p.as_os_str().is_empty()))
        .or_else(|| home.map(|h| h.join(".kube").join("config")));

    if let Some(path) = kubeconfig_path
        && let Ok(content) = fs::read_to_string(&path)
    {
        let (current_context, context_count) = parse_kubeconfig_summary(&content);
        if current_context.is_some() || context_count > 0 {
            let suggested_name = current_context
                .as_deref()
                .map(|ctx| format!("k8s-{ctx}"))
                .unwrap_or_else(|| "kubernetes".into());
            let label = if context_count == 1 {
                "context"
            } else {
                "contexts"
            };
            let summary = match &current_context {
                Some(ctx) if context_count > 0 => {
                    format!("Kubernetes context '{ctx}' ({context_count} {label})")
                }
                Some(ctx) => format!("Kubernetes context '{ctx}'"),
                None => format!("Kubeconfig ({context_count} {label})"),
            };
            let mut detail = path.display().to_string();
            if !cli_available {
                detail.push_str(" (`kubectl` CLI not found in PATH)");
            }
            let mut config = Map::new();
            if let Some(ctx) = &current_context {
                config.insert("profile".into(), Value::String(ctx.clone()));
            }
            config.insert("mode".into(), Value::String("nodes".into()));

            let already_configured = existing.iter().any(|src| {
                if src.kind != SourceKind::Kubernetes {
                    return false;
                }
                match &current_context {
                    Some(ctx) => {
                        config_str(&src.config, "profile").as_deref() == Some(ctx.as_str())
                    }
                    None => true,
                }
            });

            return Some(DetectedSource {
                kind: SourceKind::Kubernetes,
                suggested_name,
                summary,
                detail,
                config: Value::Object(config),
                already_configured,
                cli_available,
            });
        }
    }

    if cli_available {
        return Some(DetectedSource {
            kind: SourceKind::Kubernetes,
            suggested_name: "kubernetes".into(),
            summary: "Kubernetes CLI available".into(),
            detail: "Found `kubectl` in PATH".into(),
            config: Value::Object(Map::new()),
            already_configured: has_kind(existing, SourceKind::Kubernetes),
            cli_available: true,
        });
    }

    None
}

pub(super) fn parse_kubeconfig_summary(content: &str) -> (Option<String>, usize) {
    let mut current_context = None;
    let mut in_contexts = false;
    let mut item_indent: Option<usize> = None;
    let mut context_count = 0usize;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();

        if indent == 0 && !trimmed.starts_with("- ") {
            if let Some(rest) = trimmed.strip_prefix("current-context:") {
                let ctx = rest.trim().trim_matches(|c| c == '"' || c == '\'');
                if !ctx.is_empty() {
                    current_context = Some(ctx.to_string());
                }
                in_contexts = false;
                continue;
            }
            if trimmed == "contexts:" {
                in_contexts = true;
                item_indent = None;
                continue;
            }
            in_contexts = false;
            continue;
        }

        if in_contexts && trimmed.starts_with("- ") {
            let expected = *item_indent.get_or_insert(indent);
            if indent == expected {
                context_count += 1;
            }
        }
    }

    (current_context, context_count)
}

pub(super) fn discover_hetzner(
    home: Option<&Path>,
    existing: &[Source],
    path_bins: &impl Fn(&str) -> bool,
) -> Option<DetectedSource> {
    let cli_available = path_bins("hcloud");
    let config_path = home.map(|h| h.join(".config").join("hcloud").join("cli.toml"));
    let config_exists = config_path.as_ref().is_some_and(|p| p.exists());

    if !config_exists && !cli_available {
        return None;
    }

    // Never read or copy Hetzner API tokens from cli.toml; only read the
    // non-secret `active_context` name when present.
    let (summary, detail) = if let Some(path) = &config_path
        && path.exists()
    {
        let active_ctx = fs::read_to_string(path)
            .ok()
            .and_then(|content| parse_toml_string_key(&content, "active_context"));
        let summary = match active_ctx {
            Some(ctx) => format!("Hetzner CLI context '{ctx}'"),
            None => "Hetzner CLI config detected".into(),
        };
        (summary, path.display().to_string())
    } else {
        (
            "Hetzner CLI available".into(),
            "Found `hcloud` in PATH".into(),
        )
    };

    Some(DetectedSource {
        kind: SourceKind::Hetzner,
        suggested_name: "hetzner".into(),
        summary,
        detail,
        config: Value::Object(Map::new()),
        already_configured: has_kind(existing, SourceKind::Hetzner),
        cli_available,
    })
}

pub(super) fn discover_digitalocean(
    home: Option<&Path>,
    existing: &[Source],
    path_bins: &impl Fn(&str) -> bool,
) -> Option<DetectedSource> {
    let cli_available = path_bins("doctl");
    let config_path = home.map(|h| h.join(".config").join("doctl").join("config.yaml"));
    let config_exists = config_path.as_ref().is_some_and(|p| p.exists());

    if !config_exists && !cli_available {
        return None;
    }

    // Never read or copy DigitalOcean access tokens from config.yaml.
    let (summary, detail) = if let Some(path) = &config_path
        && path.exists()
    {
        (
            "DigitalOcean CLI config detected".into(),
            path.display().to_string(),
        )
    } else {
        (
            "DigitalOcean CLI available".into(),
            "Found `doctl` in PATH".into(),
        )
    };

    Some(DetectedSource {
        kind: SourceKind::DigitalOcean,
        suggested_name: "digitalocean".into(),
        summary,
        detail,
        config: Value::Object(Map::new()),
        already_configured: has_kind(existing, SourceKind::DigitalOcean),
        cli_available,
    })
}

pub(super) fn discover_docker(
    existing: &[Source],
    env_lookup: &impl Fn(&str) -> Option<String>,
) -> Vec<DetectedSource> {
    let mut results = Vec::new();

    if let Some(docker_host) = non_empty_env(env_lookup, "DOCKER_HOST") {
        let mut config = Map::new();
        config.insert("socket".into(), Value::String(docker_host.clone()));
        let already_configured = existing.iter().any(|src| {
            src.kind == SourceKind::Docker
                && config_str(&src.config, "socket").as_deref() == Some(docker_host.as_str())
        });
        results.push(DetectedSource {
            kind: SourceKind::Docker,
            suggested_name: "docker".into(),
            summary: format!("Docker host ({docker_host})"),
            detail: "From DOCKER_HOST environment variable".into(),
            config: Value::Object(config),
            already_configured,
            cli_available: true,
        });
        return results;
    }

    let docker_sock = Path::new("/var/run/docker.sock");
    if docker_sock.exists() {
        let sock = docker_sock.display().to_string();
        let mut config = Map::new();
        config.insert("socket".into(), Value::String(sock.clone()));
        results.push(DetectedSource {
            kind: SourceKind::Docker,
            suggested_name: "docker".into(),
            summary: "Local Docker socket".into(),
            detail: sock.clone(),
            config: Value::Object(config),
            already_configured: docker_socket_configured(existing, &sock),
            cli_available: true,
        });
    }

    let mut podman_candidates = Vec::new();
    if let Some(xdg) = non_empty_env(env_lookup, "XDG_RUNTIME_DIR") {
        podman_candidates.push(PathBuf::from(xdg).join("podman").join("podman.sock"));
    }
    podman_candidates.push(PathBuf::from("/run/podman/podman.sock"));

    if let Some(podman_sock) = podman_candidates.into_iter().find(|p| p.exists()) {
        let sock = podman_sock.display().to_string();
        let mut config = Map::new();
        config.insert("socket".into(), Value::String(sock.clone()));
        results.push(DetectedSource {
            kind: SourceKind::Docker,
            suggested_name: "podman".into(),
            summary: "Local Podman socket".into(),
            detail: sock.clone(),
            config: Value::Object(config),
            already_configured: docker_socket_configured(existing, &sock),
            cli_available: true,
        });
    }

    results
}

fn docker_socket_configured(existing: &[Source], socket: &str) -> bool {
    existing.iter().any(|src| {
        if src.kind != SourceKind::Docker {
            return false;
        }
        let configured_socket = config_str(&src.config, "socket");
        let ssh_host = config_str(&src.config, "ssh_host");
        configured_socket.as_deref() == Some(socket)
            || (configured_socket.is_none() && ssh_host.is_none())
    })
}

pub(super) fn discover_proxmox_env(
    existing: &[Source],
    env_lookup: &impl Fn(&str) -> Option<String>,
) -> Option<DetectedSource> {
    let endpoint = non_empty_env(env_lookup, "PVE_ENDPOINT");
    let token_id = non_empty_env(env_lookup, "PVE_TOKEN_ID");
    if endpoint.is_none() && token_id.is_none() {
        return None;
    }

    let mut config = Map::new();
    if let Some(ep) = &endpoint {
        config.insert("endpoint".into(), Value::String(ep.clone()));
    }
    if let Some(id) = &token_id {
        config.insert("auth_mode".into(), Value::String("token".into()));
        config.insert("token_id".into(), Value::String(id.clone()));
    }
    // Reference the env var name rather than reading or copying the secret.
    config.insert(
        "token_secret".into(),
        Value::String("env:PVE_TOKEN_SECRET".into()),
    );

    let summary = match &endpoint {
        Some(ep) => format!("Proxmox VE ({ep})"),
        None => "Proxmox VE (from environment)".into(),
    };
    let already_configured = existing.iter().any(|src| {
        if src.kind != SourceKind::Proxmox {
            return false;
        }
        match &endpoint {
            Some(ep) => config_str(&src.config, "endpoint")
                .is_some_and(|existing_ep| trim_slash(&existing_ep) == trim_slash(ep)),
            None => true,
        }
    });

    Some(DetectedSource {
        kind: SourceKind::Proxmox,
        suggested_name: "proxmox".into(),
        summary,
        detail: "Detected from PVE_ENDPOINT / PVE_TOKEN_ID (uses env:PVE_TOKEN_SECRET)".into(),
        config: Value::Object(config),
        already_configured,
        cli_available: true,
    })
}

pub(super) fn discover_vmware_env(
    existing: &[Source],
    env_lookup: &impl Fn(&str) -> Option<String>,
) -> Option<DetectedSource> {
    let endpoint = non_empty_env(env_lookup, "VSPHERE_ENDPOINT")?;
    let mut config = Map::new();
    config.insert("endpoint".into(), Value::String(endpoint.clone()));
    if let Some(user) = non_empty_env(env_lookup, "VSPHERE_USERNAME")
        .or_else(|| non_empty_env(env_lookup, "VSPHERE_USER"))
    {
        config.insert("username".into(), Value::String(user));
    }
    // Reference the env var name rather than reading or copying the secret.
    config.insert(
        "password".into(),
        Value::String("env:VSPHERE_PASSWORD".into()),
    );

    let already_configured = existing.iter().any(|src| {
        src.kind == SourceKind::Vmware
            && config_str(&src.config, "endpoint")
                .is_some_and(|existing_ep| trim_slash(&existing_ep) == trim_slash(&endpoint))
    });

    Some(DetectedSource {
        kind: SourceKind::Vmware,
        suggested_name: "vmware".into(),
        summary: format!("VMware vSphere ({endpoint})"),
        detail: "Detected from VSPHERE_ENDPOINT (uses env:VSPHERE_PASSWORD)".into(),
        config: Value::Object(config),
        already_configured,
        cli_available: true,
    })
}
