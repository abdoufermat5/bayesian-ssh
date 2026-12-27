use std::collections::{HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::events::PqcBadge;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NodeKind {
    LocalWorkstation,
    Bastion,
    SshHost,
    ProxmoxNode,
    ProxmoxLxc,
    ProxmoxVm,
    VmwareHost,
    VmwareVm,
    K8sCluster,
    K8sPod,
    DockerContainer,
    CloudRelay,
}

impl NodeKind {
    pub fn badge(&self) -> &'static str {
        match self {
            Self::LocalWorkstation => "LOCAL",
            Self::Bastion => "JUMP",
            Self::SshHost => "SSH",
            Self::ProxmoxNode => "PVE",
            Self::ProxmoxLxc => "LXC",
            Self::ProxmoxVm => "PVM",
            Self::VmwareHost => "ESXI",
            Self::VmwareVm => "VMW",
            Self::K8sCluster => "K8S",
            Self::K8sPod => "POD",
            Self::DockerContainer => "DOCK",
            Self::CloudRelay => "SSM",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EdgeKind {
    JumpRoute,
    LocalTunnel,
    RemoteTunnel,
    SocksProxy,
    HypervisorConsole,
    ContainerExec,
    CloudZeroIp,
}

impl EdgeKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::JumpRoute => "Jump",
            Self::LocalTunnel => "-L Tunnel",
            Self::RemoteTunnel => "-R Tunnel",
            Self::SocksProxy => "SOCKS5",
            Self::HypervisorConsole => "Console",
            Self::ContainerExec => "Exec",
            Self::CloudZeroIp => "Zero-IP",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TopologyNode {
    pub id: String,
    pub label: String,
    pub uri: String,
    pub kind: NodeKind,
    pub x: f32,
    pub y: f32,
    pub pqc: PqcBadge,
    pub latency_ms: Option<u32>,
    pub status_online: bool,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopologyEdge {
    pub id: String,
    pub from: String,
    pub to: String,
    pub kind: EdgeKind,
    pub tunnel_spec: Option<String>,
    pub pqc: PqcBadge,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TopologyGraph {
    nodes: Vec<TopologyNode>,
    edges: Vec<TopologyEdge>,
}

impl TopologyGraph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn seed_sample_fleet() -> Self {
        let mut graph = Self::new();
        let pq_hybrid = PqcBadge::PostQuantum {
            algorithm: "mlkem768x25519-sha256".to_string(),
        };
        let classical = PqcBadge::Classical {
            algorithm: "curve25519-sha256".to_string(),
        };

        let sample_nodes = [
            TopologyNode {
                id: "local".into(),
                label: "workstation".into(),
                uri: "local://shell".into(),
                kind: NodeKind::LocalWorkstation,
                x: 80.0,
                y: 220.0,
                pqc: pq_hybrid.clone(),
                latency_ms: Some(0),
                status_online: true,
                tags: vec!["local".into()],
            },
            TopologyNode {
                id: "bastion-eu".into(),
                label: "bastion-eu".into(),
                uri: "ssh://ops@bastion-eu.internal:22".into(),
                kind: NodeKind::Bastion,
                x: 300.0,
                y: 220.0,
                pqc: pq_hybrid.clone(),
                latency_ms: Some(14),
                status_online: true,
                tags: vec!["edge".into(), "eu".into()],
            },
            TopologyNode {
                id: "prod-db-01".into(),
                label: "prod-db-01".into(),
                uri: "ssh://pg@prod-db-01.internal:22".into(),
                kind: NodeKind::SshHost,
                x: 560.0,
                y: 120.0,
                pqc: pq_hybrid.clone(),
                latency_ms: Some(22),
                status_online: true,
                tags: vec!["prod".into(), "postgres".into()],
            },
            TopologyNode {
                id: "pve-lxc-104".into(),
                label: "pve-lxc-104".into(),
                uri: "pve://node01/lxc/104".into(),
                kind: NodeKind::ProxmoxLxc,
                x: 560.0,
                y: 240.0,
                pqc: classical.clone(),
                latency_ms: Some(19),
                status_online: true,
                tags: vec!["proxmox".into(), "staging".into()],
            },
            TopologyNode {
                id: "vc-vm-42".into(),
                label: "vc01/vm-42".into(),
                uri: "vsphere://vc01/vm-42".into(),
                kind: NodeKind::VmwareVm,
                x: 560.0,
                y: 350.0,
                pqc: classical,
                latency_ms: Some(31),
                status_online: true,
                tags: vec!["vmware".into(), "legacy".into()],
            },
            TopologyNode {
                id: "k8s-gw".into(),
                label: "k8s/gateway".into(),
                uri: "k8s://prod/gateway".into(),
                kind: NodeKind::K8sPod,
                x: 800.0,
                y: 120.0,
                pqc: pq_hybrid.clone(),
                latency_ms: Some(26),
                status_online: true,
                tags: vec!["prod".into(), "k8s".into()],
            },
            TopologyNode {
                id: "ssm-eu".into(),
                label: "ssm/i-0a9f".into(),
                uri: "ssm://eu-west-1/i-0a9f".into(),
                kind: NodeKind::CloudRelay,
                x: 300.0,
                y: 390.0,
                pqc: pq_hybrid.clone(),
                latency_ms: Some(48),
                status_online: true,
                tags: vec!["aws".into(), "zero-ip".into()],
            },
            TopologyNode {
                id: "redis-cache".into(),
                label: "redis-cache".into(),
                uri: "docker://redis-cache".into(),
                kind: NodeKind::DockerContainer,
                x: 800.0,
                y: 260.0,
                pqc: pq_hybrid,
                latency_ms: Some(23),
                status_online: true,
                tags: vec!["docker".into(), "cache".into()],
            },
        ];

        for node in sample_nodes {
            graph.add_node(node);
        }

        let _ = graph.connect_nodes("local", "bastion-eu", EdgeKind::JumpRoute, None);
        let _ = graph.connect_nodes(
            "bastion-eu",
            "prod-db-01",
            EdgeKind::LocalTunnel,
            Some("5432:127.0.0.1:5432".into()),
        );
        let _ = graph.connect_nodes(
            "bastion-eu",
            "pve-lxc-104",
            EdgeKind::HypervisorConsole,
            None,
        );
        let _ = graph.connect_nodes("bastion-eu", "vc-vm-42", EdgeKind::HypervisorConsole, None);
        let _ = graph.connect_nodes("prod-db-01", "k8s-gw", EdgeKind::ContainerExec, None);
        let _ = graph.connect_nodes("pve-lxc-104", "redis-cache", EdgeKind::ContainerExec, None);
        let _ = graph.connect_nodes("local", "ssm-eu", EdgeKind::CloudZeroIp, None);

        graph
    }

    pub fn nodes(&self) -> &[TopologyNode] {
        &self.nodes
    }

    pub fn edges(&self) -> &[TopologyEdge] {
        &self.edges
    }

    pub fn add_node(&mut self, node: TopologyNode) {
        if let Some(existing) = self.nodes.iter_mut().find(|n| n.id == node.id) {
            *existing = node;
        } else {
            self.nodes.push(node);
        }
    }

    pub fn move_node(&mut self, id: &str, x: f32, y: f32) -> bool {
        if let Some(node) = self.nodes.iter_mut().find(|n| n.id == id) {
            node.x = x;
            node.y = y;
            true
        } else {
            false
        }
    }

    /// Connects two nodes, rejecting self-loops, missing nodes, and duplicate edges.
    pub fn connect_nodes(
        &mut self,
        from: &str,
        to: &str,
        kind: EdgeKind,
        tunnel_spec: Option<String>,
    ) -> Option<String> {
        if from == to {
            return None;
        }
        let from_node = self.nodes.iter().find(|n| n.id == from)?;
        let to_node = self.nodes.iter().find(|n| n.id == to)?;
        if self
            .edges
            .iter()
            .any(|e| e.from == from && e.to == to && e.kind == kind)
        {
            return None;
        }
        let pqc = if from_node.pqc.is_pq() || !to_node.pqc.is_pq() {
            to_node.pqc.clone()
        } else {
            from_node.pqc.clone()
        };
        let id = Uuid::new_v4().to_string();
        self.edges.push(TopologyEdge {
            id: id.clone(),
            from: from.to_string(),
            to: to.to_string(),
            kind,
            tunnel_spec,
            pqc,
        });
        Some(id)
    }

    pub fn remove_edge(&mut self, edge_id: &str) -> bool {
        let before = self.edges.len();
        self.edges.retain(|e| e.id != edge_id);
        self.edges.len() != before
    }

    /// Computes shortest hop chain from the local workstation (or first node)
    /// to `node_id` using BFS over directed edges.
    pub fn route_chain_to(&self, node_id: &str) -> Vec<String> {
        let Some(start) = self
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::LocalWorkstation)
            .or_else(|| self.nodes.first())
            .map(|n| n.id.as_str())
        else {
            return Vec::new();
        };

        if !self.nodes.iter().any(|n| n.id == node_id) {
            return Vec::new();
        }
        if start == node_id {
            return vec![start.to_string()];
        }

        let mut queue = VecDeque::new();
        let mut visited = HashSet::new();
        let mut prev: HashMap<&str, &str> = HashMap::new();
        queue.push_back(start);
        visited.insert(start);

        while let Some(current) = queue.pop_front() {
            for edge in self.edges.iter().filter(|e| e.from == current) {
                if visited.insert(edge.to.as_str()) {
                    prev.insert(edge.to.as_str(), current);
                    if edge.to == node_id {
                        let mut chain = vec![node_id.to_string()];
                        let mut cursor = current;
                        chain.push(cursor.to_string());
                        while let Some(&p) = prev.get(cursor) {
                            chain.push(p.to_string());
                            cursor = p;
                        }
                        chain.reverse();
                        return chain;
                    }
                    queue.push_back(edge.to.as_str());
                }
            }
        }

        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_fleet_bfs_route_and_guards() {
        let mut graph = TopologyGraph::seed_sample_fleet();
        assert_eq!(
            graph.route_chain_to("prod-db-01"),
            vec!["local", "bastion-eu", "prod-db-01"]
        );
        assert_eq!(
            graph.route_chain_to("k8s-gw"),
            vec!["local", "bastion-eu", "prod-db-01", "k8s-gw"]
        );
        assert!(
            graph
                .connect_nodes("bastion-eu", "bastion-eu", EdgeKind::JumpRoute, None)
                .is_none()
        );
        assert!(
            graph
                .connect_nodes("local", "bastion-eu", EdgeKind::JumpRoute, None)
                .is_none()
        );
        let new_edge = graph
            .connect_nodes(
                "local",
                "redis-cache",
                EdgeKind::SocksProxy,
                Some("1080".into()),
            )
            .expect("new valid edge");
        assert!(graph.remove_edge(&new_edge));
    }
}
