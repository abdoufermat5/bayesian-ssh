use std::collections::{HashMap, HashSet};

use bayesian_ssh::models::{Connection, Source, Tunnel, TunnelKind};
use uuid::Uuid;

use super::layout::{
    ParsedBastionHop, classify_node_kind, connection_is_same_as_bastion, format_bastion_spec,
    format_tunnel_spec, parse_bastion_hops,
};
use crate::events::PqcBadge;
use crate::topology::{EdgeKind, NodeKind, TopologyGraph, TopologyNode};

pub(in crate::app_core) fn build_topology_from_connections(
    connections: &[Connection],
    tunnels: &[Tunnel],
    default_bastion: Option<&str>,
) -> TopologyGraph {
    let empty = HashMap::new();
    build_topology_from_connections_with_sources(connections, tunnels, default_bastion, &empty)
}

pub(in crate::app_core) fn build_topology_from_connections_with_sources(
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
