use super::{VcenterHost, VcenterVm};
use crate::services::inventory::ip_filter::{self, IpCandidate};
use serde_json::Value;
use std::net::IpAddr;

/// Parse `GET /api/vcenter/host` (supports bare array and legacy `{"value": [...]}`).
pub fn parse_vcenter_hosts(value: &Value) -> Vec<VcenterHost> {
    let items = value
        .as_array()
        .or_else(|| value.get("value").and_then(Value::as_array));
    let Some(items) = items else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for item in items {
        let Some(host) = item
            .get("host")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(host)
            .to_string();
        out.push(VcenterHost {
            host: host.to_string(),
            name,
            connection_state: item
                .get("connection_state")
                .and_then(Value::as_str)
                .map(str::to_owned),
            power_state: item
                .get("power_state")
                .and_then(Value::as_str)
                .map(str::to_owned),
        });
    }
    out
}

/// Parse `GET /api/vcenter/vm` (supports both bare array and legacy `{"value": [...]}`).
pub fn parse_vcenter_vms(value: &Value, include_powered_off: bool) -> Vec<VcenterVm> {
    let items = value
        .as_array()
        .or_else(|| value.get("value").and_then(Value::as_array));
    let Some(items) = items else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for item in items {
        let Some(vm) = item
            .get("vm")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let power_state = item
            .get("power_state")
            .and_then(Value::as_str)
            .unwrap_or("UNKNOWN")
            .to_string();
        if !include_powered_off && power_state != "POWERED_ON" {
            continue;
        }
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| vm.to_string());

        out.push(VcenterVm {
            vm: vm.to_string(),
            name,
            power_state,
            cpu_count: item.get("cpu_count").and_then(Value::as_u64),
            memory_size_mib: item.get("memory_size_MiB").and_then(Value::as_u64),
        });
    }

    out
}

/// Parse IP candidates from `GET /api/vcenter/vm/{vm}/guest/networking/interfaces`.
pub fn parse_guest_ip_candidates(value: &Value) -> Vec<IpCandidate> {
    let Some(items) = value
        .as_array()
        .or_else(|| value.get("value").and_then(Value::as_array))
    else {
        return Vec::new();
    };

    let mut candidates = Vec::new();
    for iface in items {
        let iface_name = iface
            .get("name")
            .or_else(|| iface.get("label"))
            .or_else(|| iface.get("nic"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned);
        let Some(addresses) = iface.pointer("/ip/ip_addresses").and_then(Value::as_array) else {
            continue;
        };
        for entry in addresses {
            let Some(raw) = entry.get("ip_address").and_then(Value::as_str) else {
                continue;
            };
            let cleaned = raw.trim().split('/').next().unwrap_or(raw.trim());
            let cleaned = cleaned.split('%').next().unwrap_or(cleaned);
            if let Ok(ip) = cleaned.trim().parse::<IpAddr>() {
                candidates.push(IpCandidate {
                    ip,
                    interface: iface_name.clone(),
                });
            }
        }
    }
    candidates
}

/// Select the best SSH-reachable IP from
/// `GET /api/vcenter/vm/{vm}/guest/networking/interfaces`, filtering virtual
/// and loopback addresses via [`ip_filter::select_best_ip`].
pub fn parse_guest_interfaces(value: &Value) -> Option<String> {
    let candidates = parse_guest_ip_candidates(value);
    ip_filter::select_best_ip(&candidates, None, None)
}
