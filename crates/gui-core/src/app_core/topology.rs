use std::collections::{HashMap, HashSet};

use bayesian_ssh::models::{Connection, Source, SourceKind, Tunnel, TunnelKind};
use uuid::Uuid;

use super::FleetItem;
use crate::events::PqcBadge;
use crate::topology::{EdgeKind, NodeKind, TopologyGraph, TopologyNode};

/// Human-readable display label for an inventory [`SourceKind`].
pub(super) fn source_kind_label(kind: SourceKind) -> &'static str {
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

pub(super) fn format_bastion_spec(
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

pub(super) fn connection_to_fleet_item(
    conn: &Connection,
    default_bastion: Option<&str>,
) -> FleetItem {
    let empty = HashMap::new();
    connection_to_fleet_item_with_sources(conn, default_bastion, &empty)
}

pub(super) fn connection_to_fleet_item_with_sources(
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

pub(super) fn format_tunnel_spec(tunnel: &Tunnel) -> String {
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
struct ParsedBastionHop {
    host: String,
    uri: String,
    key: String,
}

fn parse_bastion_hops(raw: &str) -> Vec<ParsedBastionHop> {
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

fn connection_is_same_as_bastion(conn: &Connection, bastion_raw: &str) -> bool {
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

fn classify_node_kind(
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

pub(super) fn build_topology_from_connections(
    connections: &[Connection],
    tunnels: &[Tunnel],
    default_bastion: Option<&str>,
) -> TopologyGraph {
    let empty = HashMap::new();
    build_topology_from_connections_with_sources(connections, tunnels, default_bastion, &empty)
}

pub(super) fn build_topology_from_connections_with_sources(
    connections: &[Connection],
    tunnels: &[Tunnel],
    default_bastion: Option<&str>,
    sources_by_id: &HashMap<Uuid, Source>,
) -> TopologyGraph {
    let mut graph = TopologyGraph::new();
    graph.add_node(TopologyNode {
        id: "local".into(),
        label: "workstation".into(),
        uri: "local://shell".into(),
        kind: NodeKind::LocalWorkstation,
        x: 80.0,
        y: 220.0,
        pqc: PqcBadge::PostQuantum {
            algorithm: "local-pty".to_string(),
        },
        latency_ms: Some(0),
        status_online: true,
        tags: vec!["local".into()],
    });

    if connections.is_empty() {
        return graph;
    }

    let mut conn_node_by_key: HashMap<String, String> = HashMap::new();
    for conn in connections {
        let node_id = conn.id.to_string();
        conn_node_by_key.insert(conn.name.trim().to_ascii_lowercase(), node_id.clone());
        conn_node_by_key.insert(conn.host.trim().to_ascii_lowercase(), node_id.clone());
        conn_node_by_key.insert(
            format!(
                "{}@{}",
                conn.user.trim().to_ascii_lowercase(),
                conn.host.trim().to_ascii_lowercase()
            ),
            node_id.clone(),
        );
        for alias in &conn.aliases {
            let trimmed = alias.trim();
            if !trimmed.is_empty() {
                conn_node_by_key.insert(trimmed.to_ascii_lowercase(), node_id.clone());
            }
        }
    }

    let mut conn_hop_chains: HashMap<Uuid, Vec<String>> = HashMap::new();
    let mut referenced_bastions: HashSet<String> = HashSet::new();
    let mut external_bastions: Vec<(String, ParsedBastionHop)> = Vec::new();
    let mut seen_external: HashSet<String> = HashSet::new();

    for conn in connections {
        let effective_bastion =
            format_bastion_spec(conn.bastion.as_deref(), conn.bastion_user.as_deref()).or_else(
                || {
                    default_bastion
                        .filter(|def| !connection_is_same_as_bastion(conn, def))
                        .map(ToOwned::to_owned)
                },
            );

        let Some(bastion_raw) = effective_bastion else {
            continue;
        };
        let hops = parse_bastion_hops(&bastion_raw);
        if hops.is_empty() {
            continue;
        }

        let self_id = conn.id.to_string();
        let mut chain_ids = Vec::with_capacity(hops.len());
        for hop in hops {
            let hop_node_id = if let Some(existing_id) = conn_node_by_key.get(&hop.key) {
                if existing_id == &self_id {
                    continue;
                }
                existing_id.clone()
            } else {
                let ext_id = format!("bastion:{}", hop.key);
                if seen_external.insert(ext_id.clone()) {
                    external_bastions.push((ext_id.clone(), hop));
                }
                ext_id
            };
            referenced_bastions.insert(hop_node_id.clone());
            chain_ids.push(hop_node_id);
        }

        if !chain_ids.is_empty() {
            conn_hop_chains.insert(conn.id, chain_ids);
        }
    }

    // First pass: classify node kinds and build O(N) hypervisor lookup maps.
    let mut node_kinds: HashMap<Uuid, NodeKind> = HashMap::with_capacity(connections.len());
    let mut hypervisor_by_source_node: HashMap<(Uuid, String), String> = HashMap::new();
    let mut hypervisor_by_node_name: HashMap<String, String> = HashMap::new();

    for conn in connections {
        let node_id = conn.id.to_string();
        let is_bastion = referenced_bastions.contains(&node_id)
            || conn
                .tags
                .iter()
                .any(|t| t.eq_ignore_ascii_case("bastion") || t.eq_ignore_ascii_case("jump"));
        let source_kind = conn
            .source_id
            .and_then(|sid| sources_by_id.get(&sid))
            .map(|src| src.kind);
        let kind = classify_node_kind(conn, source_kind, is_bastion);
        node_kinds.insert(conn.id, kind);

        if matches!(kind, NodeKind::ProxmoxNode | NodeKind::VmwareHost) {
            let node_key = conn
                .provider_meta
                .as_ref()
                .and_then(|m| m.node.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(conn.name.trim())
                .to_ascii_lowercase();
            if let Some(sid) = conn.source_id {
                hypervisor_by_source_node.insert((sid, node_key.clone()), node_id.clone());
            }
            hypervisor_by_node_name
                .entry(node_key)
                .or_insert_with(|| node_id.clone());
        }
    }

    let mut bastion_row = 0usize;
    let mut direct_row = 0usize;
    let mut child_row = 0usize;

    for (bastion_id, hop) in &external_bastions {
        graph.add_node(TopologyNode {
            id: bastion_id.clone(),
            label: hop.host.clone(),
            uri: hop.uri.clone(),
            kind: NodeKind::Bastion,
            x: 300.0,
            y: 110.0 + bastion_row as f32 * 110.0,
            pqc: PqcBadge::Unknown,
            latency_ms: None,
            status_online: true,
            tags: vec!["bastion".into()],
        });
        bastion_row += 1;
    }

    for conn in connections {
        let node_id = conn.id.to_string();
        let has_bastion = conn_hop_chains.contains_key(&conn.id);
        let kind = node_kinds
            .get(&conn.id)
            .copied()
            .unwrap_or(NodeKind::SshHost);
        let is_guest = matches!(
            kind,
            NodeKind::ProxmoxLxc | NodeKind::ProxmoxVm | NodeKind::VmwareVm
        );

        let (x, y) = match kind {
            NodeKind::Bastion
            | NodeKind::ProxmoxNode
            | NodeKind::VmwareHost
            | NodeKind::K8sCluster
            | NodeKind::CloudRelay => {
                let y = 110.0 + bastion_row as f32 * 110.0;
                bastion_row += 1;
                (300.0, y)
            }
            _ if has_bastion || is_guest => {
                let y = 110.0 + child_row as f32 * 110.0;
                child_row += 1;
                (580.0, y)
            }
            _ => {
                let y = 110.0 + direct_row as f32 * 110.0;
                direct_row += 1;
                (340.0, y)
            }
        };

        let uri = if conn.has_ssh_host() {
            format!("ssh://{}@{}:{}", conn.user, conn.host, conn.port)
        } else {
            conn.effective_console_uri()
                .unwrap_or(conn.host.as_str())
                .to_string()
        };

        graph.add_node(TopologyNode {
            id: node_id,
            label: conn.name.clone(),
            uri,
            kind,
            x,
            y,
            pqc: PqcBadge::Unknown,
            latency_ms: None,
            status_online: conn.stale_since.is_none(),
            tags: conn.tags.clone(),
        });
    }

    let mut has_incoming: HashSet<String> = HashSet::with_capacity(connections.len() * 2);

    // Emit HypervisorConsole edges connecting each ProxmoxNode/VmwareHost to its hosted guests.
    for conn in connections {
        let kind = node_kinds
            .get(&conn.id)
            .copied()
            .unwrap_or(NodeKind::SshHost);
        if !matches!(
            kind,
            NodeKind::ProxmoxLxc | NodeKind::ProxmoxVm | NodeKind::VmwareVm
        ) {
            continue;
        }
        let Some(node_name) = conn
            .provider_meta
            .as_ref()
            .and_then(|m| m.node.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
        else {
            continue;
        };
        let target_id = conn.id.to_string();
        let parent_id = conn
            .source_id
            .and_then(|sid| hypervisor_by_source_node.get(&(sid, node_name.clone())))
            .or_else(|| {
                if conn.source_id.is_none() {
                    hypervisor_by_node_name.get(&node_name)
                } else {
                    None
                }
            });
        if let Some(parent_id) = parent_id
            && parent_id != &target_id
            && graph
                .connect_nodes(parent_id, &target_id, EdgeKind::HypervisorConsole, None)
                .is_some()
        {
            has_incoming.insert(target_id);
        }
    }

    for conn in connections {
        let target_id = conn.id.to_string();
        if let Some(chain) = conn_hop_chains.get(&conn.id) {
            let mut prev = "local".to_string();
            for hop_id in chain {
                if graph
                    .connect_nodes(&prev, hop_id, EdgeKind::JumpRoute, None)
                    .is_some()
                {
                    has_incoming.insert(hop_id.clone());
                }
                prev = hop_id.clone();
            }
            if graph
                .connect_nodes(&prev, &target_id, EdgeKind::JumpRoute, None)
                .is_some()
            {
                has_incoming.insert(target_id);
            }
        } else if !has_incoming.contains(&target_id)
            && graph
                .connect_nodes("local", &target_id, EdgeKind::JumpRoute, None)
                .is_some()
        {
            has_incoming.insert(target_id);
        }
    }

    for (bastion_id, _) in &external_bastions {
        if !has_incoming.contains(bastion_id)
            && graph
                .connect_nodes("local", bastion_id, EdgeKind::JumpRoute, None)
                .is_some()
        {
            has_incoming.insert(bastion_id.clone());
        }
    }

    for tunnel in tunnels {
        let target_id = tunnel.connection_id.to_string();
        let edge_kind = match tunnel.kind {
            TunnelKind::Local => EdgeKind::LocalTunnel,
            TunnelKind::Remote => EdgeKind::RemoteTunnel,
            TunnelKind::Dynamic => EdgeKind::SocksProxy,
        };
        let _ = graph.connect_nodes(
            "local",
            &target_id,
            edge_kind,
            Some(format_tunnel_spec(tunnel)),
        );
    }

    graph
}
