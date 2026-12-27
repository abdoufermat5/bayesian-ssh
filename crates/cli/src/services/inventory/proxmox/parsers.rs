//! JSON response parsers for Proxmox VE cluster and guest network endpoints.

use super::{ClusterVmResource, PveGuestKind};
use serde_json::Value;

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

        out.push(ClusterVmResource {
            node: node.to_string(),
            kind,
            vmid,
            name,
            status,
            tags,
            template,
        });
    }

    out
}

/// Extract the best non-loopback IP from `/api2/json/nodes/{node}/lxc/{vmid}/interfaces`.
/// Prefers IPv4 over IPv6 and strips CIDR suffixes.
pub fn parse_lxc_interfaces(value: &Value) -> Option<String> {
    let items = value.get("data").and_then(Value::as_array)?;
    let mut ipv6_fallback: Option<String> = None;

    for iface in items {
        let name = iface
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if name == "lo" {
            continue;
        }
        if let Some(ip4) = iface.get("inet").and_then(Value::as_str)
            && let Some(clean) = normalize_ip(ip4)
            && is_usable_ipv4(&clean)
        {
            return Some(clean);
        }
        if ipv6_fallback.is_none()
            && let Some(ip6) = iface.get("inet6").and_then(Value::as_str)
            && let Some(clean) = normalize_ip(ip6)
            && is_usable_ipv6(&clean)
        {
            ipv6_fallback = Some(clean);
        }
    }

    ipv6_fallback
}

/// Extract the best non-loopback IP from QEMU Guest Agent `network-get-interfaces` output.
/// Prefers IPv4 over IPv6.
pub fn parse_qemu_agent_interfaces(value: &Value) -> Option<String> {
    let result = value
        .pointer("/data/result")
        .or_else(|| value.get("result"))
        .and_then(Value::as_array)?;

    let mut ipv6_fallback: Option<String> = None;

    for iface in result {
        let name = iface
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if name == "lo" || name.starts_with("Loopback") {
            continue;
        }
        let Some(addrs) = iface.get("ip-addresses").and_then(Value::as_array) else {
            continue;
        };
        for addr in addrs {
            let ip_type = addr
                .get("ip-address-type")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let Some(raw) = addr.get("ip-address").and_then(Value::as_str) else {
                continue;
            };
            let Some(clean) = normalize_ip(raw) else {
                continue;
            };
            match ip_type {
                "ipv4" if is_usable_ipv4(&clean) => return Some(clean),
                "ipv6" if ipv6_fallback.is_none() && is_usable_ipv6(&clean) => {
                    ipv6_fallback = Some(clean);
                }
                _ => {}
            }
        }
    }

    ipv6_fallback
}

fn normalize_ip(raw: &str) -> Option<String> {
    let stripped = raw.trim().split('/').next()?.trim();
    if stripped.is_empty() {
        None
    } else {
        Some(stripped.to_string())
    }
}

fn is_usable_ipv4(ip: &str) -> bool {
    ip.parse::<std::net::Ipv4Addr>()
        .is_ok_and(|addr| !addr.is_loopback() && !addr.is_link_local() && !addr.is_unspecified())
}

fn is_usable_ipv6(ip: &str) -> bool {
    ip.parse::<std::net::Ipv6Addr>().is_ok_and(|addr| {
        !addr.is_loopback()
            && !addr.is_unspecified()
            && !ip.to_ascii_lowercase().starts_with("fe80:")
    })
}
