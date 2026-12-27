//! JSON response parsers for Proxmox VE cluster and guest network endpoints.

use super::super::ip_filter::{IpCandidate, select_best_ip};
use super::{ClusterVmResource, PveGuestKind};
use serde_json::Value;
use std::collections::HashMap;
use std::net::IpAddr;

/// Cluster metadata extracted from `/api2/json/cluster/status`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClusterStatusInfo {
    pub cluster_name: Option<String>,
    pub node_ips: HashMap<String, String>,
}

/// Parsed hypervisor host node record from `/api2/json/cluster/resources?type=node`
/// or `/api2/json/nodes`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClusterNodeResource {
    pub node: String,
    pub status: String,
    pub cpus: Option<u32>,
    pub memory_mb: Option<u64>,
}

/// Parse `/api2/json/cluster/status` into cluster name and `node -> ip` map.
pub fn parse_cluster_status(value: &Value) -> ClusterStatusInfo {
    let mut info = ClusterStatusInfo::default();
    let Some(items) = value.get("data").and_then(Value::as_array) else {
        return info;
    };

    for item in items {
        let kind = item.get("type").and_then(Value::as_str).unwrap_or_default();
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());

        match kind {
            "cluster" => {
                if info.cluster_name.is_none() {
                    info.cluster_name = name.map(str::to_owned);
                }
            }
            "node" => {
                if let (Some(node_name), Some(ip)) = (
                    name,
                    item.get("ip")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty()),
                ) {
                    info.node_ips.insert(node_name.to_owned(), ip.to_owned());
                }
            }
            _ => {}
        }
    }

    info
}

/// Parse `/api2/json/cluster/resources?type=node` (or `/api2/json/nodes`) JSON
/// into filtered hypervisor host node records.
pub fn parse_cluster_nodes(value: &Value, node_filter: Option<&str>) -> Vec<ClusterNodeResource> {
    let Some(items) = value.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };

    let filter = node_filter
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    let mut out = Vec::new();
    for item in items {
        if let Some(kind_str) = item.get("type").and_then(Value::as_str)
            && !kind_str.eq_ignore_ascii_case("node")
        {
            continue;
        }
        let Some(node) = item
            .get("node")
            .and_then(Value::as_str)
            .or_else(|| {
                item.get("id")
                    .and_then(Value::as_str)
                    .and_then(|id| id.strip_prefix("node/"))
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if let Some(ref f) = filter
            && node.to_ascii_lowercase() != *f
        {
            continue;
        }

        let status = item
            .get("status")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("unknown")
            .to_string();

        out.push(ClusterNodeResource {
            node: node.to_string(),
            status,
            cpus: parse_cpus(item.get("maxcpu")),
            memory_mb: parse_memory_mb(item.get("maxmem")),
        });
    }

    out
}

/// Parse `/api2/json/cluster/resources?type=vm` JSON into filtered guest records.
pub fn parse_cluster_resources(
    value: &Value,
    node_filter: Option<&str>,
    include_stopped: bool,
) -> Vec<ClusterVmResource> {
    let Some(items) = value.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };

    let filter = node_filter
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    let mut out = Vec::new();
    for item in items {
        let Some(kind_str) = item.get("type").and_then(Value::as_str) else {
            continue;
        };
        let Some(kind) = PveGuestKind::parse(kind_str) else {
            continue;
        };
        if !matches!(kind, PveGuestKind::Qemu | PveGuestKind::Lxc) {
            continue;
        }
        let template = item
            .get("template")
            .and_then(|v| v.as_u64().or_else(|| v.as_bool().map(u64::from)))
            .unwrap_or(0)
            != 0;
        if template {
            continue;
        }
        let Some(node) = item
            .get("node")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if let Some(ref f) = filter
            && node.to_ascii_lowercase() != *f
        {
            continue;
        }
        let Some(vmid) = item
            .get("vmid")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
        else {
            continue;
        };
        let status = item
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        if !include_stopped && status != "running" {
            continue;
        }
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{kind}-{vmid}"));
        let tags = item
            .get("tags")
            .and_then(Value::as_str)
            .map(|raw| {
                raw.split([';', ',', ' '])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let pool = item
            .get("pool")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        out.push(ClusterVmResource {
            node: node.to_string(),
            kind,
            vmid,
            name,
            status,
            tags,
            pool,
            cpus: parse_cpus(item.get("maxcpu")),
            memory_mb: parse_memory_mb(item.get("maxmem")),
            template,
        });
    }

    out
}

/// Extract interface-preserving IP candidates from
/// `/api2/json/nodes/{node}/lxc/{vmid}/interfaces`.
pub fn parse_lxc_interface_candidates(value: &Value) -> Vec<IpCandidate> {
    let Some(items) = value.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();

    for iface in items {
        let interface = iface
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        for key in ["inet", "inet6"] {
            if let Some(raw) = iface.get(key).and_then(Value::as_str)
                && let Some(ip) = parse_ip_addr(raw)
            {
                out.push(IpCandidate {
                    ip,
                    interface: interface.clone(),
                });
            }
        }
    }

    out
}

/// Extract the best usable IP from `/api2/json/nodes/{node}/lxc/{vmid}/interfaces`.
pub fn parse_lxc_interfaces(value: &Value) -> Option<String> {
    let candidates = parse_lxc_interface_candidates(value);
    select_best_ip(&candidates, None, None)
}

/// Extract interface-preserving IP candidates from QEMU Guest Agent
/// `network-get-interfaces` output.
pub fn parse_qemu_agent_interface_candidates(value: &Value) -> Vec<IpCandidate> {
    let Some(result) = value
        .pointer("/data/result")
        .or_else(|| value.get("result"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for iface in result {
        let interface = iface
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let Some(addrs) = iface.get("ip-addresses").and_then(Value::as_array) else {
            continue;
        };
        for addr in addrs {
            if let Some(raw) = addr.get("ip-address").and_then(Value::as_str)
                && let Some(ip) = parse_ip_addr(raw)
            {
                out.push(IpCandidate {
                    ip,
                    interface: interface.clone(),
                });
            }
        }
    }

    out
}

/// Extract the best usable IP from QEMU Guest Agent `network-get-interfaces` output.
pub fn parse_qemu_agent_interfaces(value: &Value) -> Option<String> {
    let candidates = parse_qemu_agent_interface_candidates(value);
    select_best_ip(&candidates, None, None)
}

fn parse_ip_addr(raw: &str) -> Option<IpAddr> {
    let without_cidr = raw.trim().split('/').next()?;
    let without_zone = without_cidr.split('%').next()?;
    without_zone.trim().parse::<IpAddr>().ok()
}

fn parse_cpus(value: Option<&Value>) -> Option<u32> {
    let v = value?;
    v.as_u64().and_then(|n| u32::try_from(n).ok()).or_else(|| {
        v.as_f64()
            .filter(|f| *f >= 0.0 && *f <= f64::from(u32::MAX))
            .map(|f| f.round() as u32)
    })
}

fn parse_memory_mb(value: Option<&Value>) -> Option<u64> {
    value
        .and_then(Value::as_u64)
        .map(|bytes| bytes / (1024 * 1024))
}
