use std::collections::HashMap;

use bayesian_ssh::models::{Connection, Source, SourceKind, Tunnel, TunnelKind};
use uuid::Uuid;

use crate::app_core::FleetItem;
use crate::events::PqcBadge;
use crate::topology::NodeKind;

/// Human-readable display label for an inventory [`SourceKind`].
pub(in crate::app_core) fn source_kind_label(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Proxmox => "Proxmox",
        SourceKind::Vmware => "VMware",
        SourceKind::Aws => "AWS",
        SourceKind::Gcp => "GCP",
        SourceKind::Azure => "Azure",
        SourceKind::Hetzner => "Hetzner",
        SourceKind::DigitalOcean => "DigitalOcean",
        SourceKind::Kubernetes => "Kubernetes",
        SourceKind::Docker => "Docker",
        SourceKind::Tailscale => "Tailscale",
        SourceKind::SshConfig => "SSH Config",
        SourceKind::Ansible => "Ansible",
        SourceKind::Terraform => "Terraform",
        SourceKind::Team => "Team",
    }
}

fn provider_name_label(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "proxmox" | "pve" => Some("Proxmox"),
        "vmware" | "vsphere" | "vcenter" | "esxi" => Some("VMware"),
        "aws" | "ec2" => Some("AWS"),
        "gcp" | "gce" => Some("GCP"),
        "azure" => Some("Azure"),
        "hetzner" | "hcloud" => Some("Hetzner"),
        "digitalocean" | "do" => Some("DigitalOcean"),
        "kubernetes" | "k8s" => Some("Kubernetes"),
        "docker" | "podman" => Some("Docker"),
        "tailscale" => Some("Tailscale"),
        "ssh-config" | "ssh_config" => Some("SSH Config"),
        "ansible" => Some("Ansible"),
        "terraform" | "tf" => Some("Terraform"),
        "team" => Some("Team"),
        _ => None,
    }
}

fn scheme_source_label(uri: &str) -> Option<&'static str> {
    let lower = uri.trim().to_ascii_lowercase();
    if lower.starts_with("pve://") {
        Some("Proxmox")
    } else if lower.starts_with("vsphere://") {
        Some("VMware")
    } else if lower.starts_with("k8s://") {
        Some("Kubernetes")
    } else if lower.starts_with("docker://") {
        Some("Docker")
    } else if lower.starts_with("ssm://") {
        Some("AWS SSM")
    } else {
        None
    }
}

pub(in crate::app_core) fn format_bastion_spec(
    bastion: Option<&str>,
    bastion_user: Option<&str>,
) -> Option<String> {
    let raw = bastion.map(str::trim).filter(|b| !b.is_empty())?;
    if raw.eq_ignore_ascii_case("none") {
        return None;
    }
    if raw.contains('@') || raw.contains(',') {
        return Some(raw.to_string());
    }
    match bastion_user.map(str::trim).filter(|u| !u.is_empty()) {
        Some(user) => Some(format!("{user}@{raw}")),
        None => Some(raw.to_string()),
    }
}

pub(in crate::app_core) fn connection_to_fleet_item(
    conn: &Connection,
    default_bastion: Option<&str>,
) -> FleetItem {
    let empty = HashMap::new();
    connection_to_fleet_item_with_sources(conn, default_bastion, &empty)
}

pub(in crate::app_core) fn connection_to_fleet_item_with_sources(
    conn: &Connection,
    default_bastion: Option<&str>,
    sources_by_id: &HashMap<Uuid, Source>,
) -> FleetItem {
    let is_prod = conn
        .tags
        .iter()
        .any(|t| t.eq_ignore_ascii_case("prod") || t.eq_ignore_ascii_case("production"));
    let source = conn.source_id.and_then(|id| sources_by_id.get(&id));
    let has_ssh_host = conn.has_ssh_host();
    let console_uri = conn.effective_console_uri().map(str::to_string);
    let source_kind = source
        .map(|src| source_kind_label(src.kind))
        .or_else(|| {
            conn.provider_meta
                .as_ref()
                .and_then(|m| m.provider.as_deref())
                .and_then(provider_name_label)
        })
        .or_else(|| console_uri.as_deref().and_then(scheme_source_label))
        .or_else(|| scheme_source_label(&conn.host))
        .unwrap_or("SSH")
        .to_string();
    let host_uri = if has_ssh_host {
        format!("ssh://{}@{}:{}", conn.user, conn.host, conn.port)
    } else if let Some(ref uri) = console_uri {
        uri.clone()
    } else {
        conn.host.trim().to_string()
    };
    let explicit_bastion =
        format_bastion_spec(conn.bastion.as_deref(), conn.bastion_user.as_deref());
    let bastion = explicit_bastion.or_else(|| {
        default_bastion
            .filter(|def| !connection_is_same_as_bastion(conn, def))
            .map(ToOwned::to_owned)
    });
    let stale = conn.stale_since.is_some();
    FleetItem {
        id: conn.id,
        name: conn.name.clone(),
        host_uri,
        source_kind,
        pqc: PqcBadge::Unknown,
        online: !stale,
        latency_ms: None,
        tags: conn.tags.clone(),
        is_prod,
        bastion,
        source_id: conn.source_id,
        source_name: source.map(|s| s.name.clone()),
        console_uri,
        has_ssh_host,
        provider_meta: conn.provider_meta.clone(),
        local_overrides: conn.local_overrides.clone(),
        stale,
    }
}

pub(in crate::app_core) fn format_tunnel_spec(tunnel: &Tunnel) -> String {
    match tunnel.kind {
        TunnelKind::Local => format!(
            "-L {}:{}:{}:{}",
            tunnel.bind_host,
            tunnel.bind_port,
            tunnel.remote_host.as_deref().unwrap_or("127.0.0.1"),
            tunnel.remote_port.unwrap_or(tunnel.bind_port),
        ),
        TunnelKind::Remote => format!(
            "-R {}:{}:{}:{}",
            tunnel.bind_host,
            tunnel.bind_port,
            tunnel.remote_host.as_deref().unwrap_or("127.0.0.1"),
            tunnel.remote_port.unwrap_or(tunnel.bind_port),
        ),
        TunnelKind::Dynamic => format!("-D {}:{}", tunnel.bind_host, tunnel.bind_port),
    }
}

#[derive(Debug, Clone)]
pub(super) struct ParsedBastionHop {
    pub(super) host: String,
    pub(super) uri: String,
    pub(super) key: String,
}

pub(super) fn parse_bastion_hops(raw: &str) -> Vec<ParsedBastionHop> {
    raw.split(',')
        .filter_map(|segment| {
            let trimmed = segment.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
                return None;
            }
            let without_scheme = trimmed.strip_prefix("ssh://").unwrap_or(trimmed);
            let (user, host_port) = match without_scheme.rsplit_once('@') {
                Some((u, hp)) if !u.is_empty() && !hp.is_empty() => (Some(u), hp),
                _ => (None, without_scheme),
            };
            let (host, port) = if let Some(rest) = host_port.strip_prefix('[') {
                if let Some((bracketed, after)) = rest.split_once(']') {
                    let p = after.strip_prefix(':').and_then(|s| s.parse::<u16>().ok());
                    (bracketed, p)
                } else {
                    (host_port, None)
                }
            } else if let Some((h, p_str)) = host_port.rsplit_once(':')
                && let Ok(p) = p_str.parse::<u16>()
            {
                (h, Some(p))
            } else {
                (host_port, None)
            };
            let host = host.trim();
            if host.is_empty() {
                return None;
            }
            let uri = match (user, port) {
                (Some(u), Some(p)) => format!("ssh://{u}@{host}:{p}"),
                (Some(u), None) => format!("ssh://{u}@{host}"),
                (None, Some(p)) => format!("ssh://{host}:{p}"),
                (None, None) => format!("ssh://{host}"),
            };
            Some(ParsedBastionHop {
                host: host.to_string(),
                uri,
                key: host.to_ascii_lowercase(),
            })
        })
        .collect()
}

pub(super) fn connection_is_same_as_bastion(conn: &Connection, bastion_raw: &str) -> bool {
    if conn.tags.iter().any(|t| {
        matches!(
            t.to_ascii_lowercase().as_str(),
            "bastion" | "jump" | "direct" | "no-bastion"
        )
    }) {
        return true;
    }
    let name_lc = conn.name.to_ascii_lowercase();
    let host_lc = conn.host.to_ascii_lowercase();
    parse_bastion_hops(bastion_raw)
        .iter()
        .any(|hop| hop.key == name_lc || hop.key == host_lc)
}

pub(super) fn classify_node_kind(
    conn: &Connection,
    source_kind: Option<SourceKind>,
    is_bastion: bool,
) -> NodeKind {
    let meta_provider = conn
        .provider_meta
        .as_ref()
        .and_then(|m| m.provider.as_deref())
        .map(|s| s.trim().to_ascii_lowercase());
    let resource_kind = conn
        .provider_meta
        .as_ref()
        .and_then(|m| m.resource_kind.as_deref())
        .map(|s| s.trim().to_ascii_lowercase());
    let effective_console = conn
        .effective_console_uri()
        .map(|s| s.trim().to_ascii_lowercase());

    let is_proxmox = source_kind == Some(SourceKind::Proxmox)
        || matches!(meta_provider.as_deref(), Some("proxmox" | "pve"))
        || effective_console
            .as_deref()
            .is_some_and(|u| u.starts_with("pve://"));
    let is_vmware = source_kind == Some(SourceKind::Vmware)
        || matches!(
            meta_provider.as_deref(),
            Some("vmware" | "vsphere" | "vcenter" | "esxi")
        )
        || effective_console
            .as_deref()
            .is_some_and(|u| u.starts_with("vsphere://"));
    let is_k8s = source_kind == Some(SourceKind::Kubernetes)
        || matches!(meta_provider.as_deref(), Some("kubernetes" | "k8s"))
        || effective_console
            .as_deref()
            .is_some_and(|u| u.starts_with("k8s://"));
    let is_docker = source_kind == Some(SourceKind::Docker)
        || matches!(meta_provider.as_deref(), Some("docker" | "podman"))
        || effective_console
            .as_deref()
            .is_some_and(|u| u.starts_with("docker://"));

    if is_proxmox {
        return match resource_kind.as_deref() {
            Some("node") => NodeKind::ProxmoxNode,
            Some("lxc") => NodeKind::ProxmoxLxc,
            Some("qemu" | "vm") => NodeKind::ProxmoxVm,
            _ => match effective_console.as_deref() {
                Some(u) if u.contains("/lxc/") => NodeKind::ProxmoxLxc,
                Some(u) if u.contains("/qemu/") => NodeKind::ProxmoxVm,
                _ => NodeKind::ProxmoxNode,
            },
        };
    }
    if is_vmware {
        return match resource_kind.as_deref() {
            Some("esxi" | "host" | "node") => NodeKind::VmwareHost,
            Some("vm") => NodeKind::VmwareVm,
            _ => NodeKind::VmwareVm,
        };
    }
    if is_k8s {
        return match resource_kind.as_deref() {
            Some("node" | "cluster") => NodeKind::K8sCluster,
            _ => NodeKind::K8sPod,
        };
    }
    if is_docker {
        return NodeKind::DockerContainer;
    }
    if effective_console
        .as_deref()
        .is_some_and(|u| u.starts_with("ssm://"))
    {
        return NodeKind::CloudRelay;
    }
    if is_bastion {
        NodeKind::Bastion
    } else {
        NodeKind::SshHost
    }
}
