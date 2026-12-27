use std::collections::{HashMap, HashSet};

use bayesian_ssh::models::{Connection, Tunnel, TunnelKind};
use uuid::Uuid;

use super::FleetItem;
use crate::events::PqcBadge;
use crate::topology::{EdgeKind, NodeKind, TopologyGraph, TopologyNode};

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
    let is_prod = conn
        .tags
        .iter()
        .any(|t| t.eq_ignore_ascii_case("prod") || t.eq_ignore_ascii_case("production"));
    let host_trimmed = conn.host.trim();
    let has_scheme = host_trimmed.contains("://");
    let source_kind = if has_scheme {
        let lower = host_trimmed.to_ascii_lowercase();
        if lower.starts_with("pve://") {
            "Proxmox".to_string()
        } else if lower.starts_with("vsphere://") {
            "VMware".to_string()
        } else if lower.starts_with("k8s://") {
            "Kubernetes".to_string()
        } else if lower.starts_with("docker://") {
            "Docker".to_string()
        } else if lower.starts_with("ssm://") {
            "AWS SSM".to_string()
        } else if conn.source_id.is_some() {
            "Synced".to_string()
        } else {
            "SSH".to_string()
        }
    } else if conn.source_id.is_some() {
        "Synced".to_string()
    } else {
        "SSH".to_string()
    };
    let host_uri = if has_scheme {
        host_trimmed.to_string()
    } else {
        format!("ssh://{}@{}:{}", conn.user, conn.host, conn.port)
    };
    let explicit_bastion =
        format_bastion_spec(conn.bastion.as_deref(), conn.bastion_user.as_deref());
    let bastion = explicit_bastion.or_else(|| {
        default_bastion
            .filter(|def| !connection_is_same_as_bastion(conn, def))
            .map(ToOwned::to_owned)
    });
    FleetItem {
        id: conn.id,
        name: conn.name.clone(),
        host_uri,
        source_kind,
        pqc: PqcBadge::Unknown,
        online: conn.stale_since.is_none(),
        latency_ms: None,
        tags: conn.tags.clone(),
        is_prod,
        bastion,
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

pub(super) fn build_topology_from_connections(
    connections: &[Connection],
    tunnels: &[Tunnel],
    default_bastion: Option<&str>,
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

    let mut bastion_row = 0usize;
    let mut direct_row = 0usize;
    let mut behind_bastion_row = 0usize;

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
        let is_bastion = referenced_bastions.contains(&node_id)
            || conn
                .tags
                .iter()
                .any(|t| t.eq_ignore_ascii_case("bastion") || t.eq_ignore_ascii_case("jump"));

        let (kind, x, y) = if is_bastion {
            let y = 110.0 + bastion_row as f32 * 110.0;
            bastion_row += 1;
            (NodeKind::Bastion, 300.0, y)
        } else if has_bastion {
            let y = 110.0 + behind_bastion_row as f32 * 110.0;
            behind_bastion_row += 1;
            (NodeKind::SshHost, 580.0, y)
        } else {
            let y = 110.0 + direct_row as f32 * 110.0;
            direct_row += 1;
            (NodeKind::SshHost, 340.0, y)
        };

        graph.add_node(TopologyNode {
            id: node_id,
            label: conn.name.clone(),
            uri: format!("ssh://{}@{}:{}", conn.user, conn.host, conn.port),
            kind,
            x,
            y,
            pqc: PqcBadge::Unknown,
            latency_ms: None,
            status_online: conn.stale_since.is_none(),
            tags: conn.tags.clone(),
        });
    }

    for conn in connections {
        let target_id = conn.id.to_string();
        if let Some(chain) = conn_hop_chains.get(&conn.id) {
            let mut prev = "local".to_string();
            for hop_id in chain {
                let _ = graph.connect_nodes(&prev, hop_id, EdgeKind::JumpRoute, None);
                prev = hop_id.clone();
            }
            let _ = graph.connect_nodes(&prev, &target_id, EdgeKind::JumpRoute, None);
        } else {
            let _ = graph.connect_nodes("local", &target_id, EdgeKind::JumpRoute, None);
        }
    }

    for (bastion_id, _) in &external_bastions {
        let has_incoming = graph.edges().iter().any(|e| &e.to == bastion_id);
        if !has_incoming {
            let _ = graph.connect_nodes("local", bastion_id, EdgeKind::JumpRoute, None);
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
