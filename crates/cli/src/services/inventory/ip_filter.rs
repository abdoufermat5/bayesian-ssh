//! Smart IP selection, virtual NIC filtering, CIDR matching, and cloud-init parsing.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

const VIRTUAL_IFACE_PREFIXES: &[&str] = &[
    "loopback", "docker", "br-", "veth", "virbr", "cni", "flannel", "cali", "tunl", "kube",
    "podman", "cilium", "lxcbr", "dummy", "sit", "ip6tnl", "teredo", "isatap",
];

/// A discovered IP address paired with the interface or config key it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpCandidate {
    /// Parsed IPv4 or IPv6 address.
    pub ip: IpAddr,
    /// Optional interface name (e.g. `"eth0"`, `"tailscale0"`, `"ipconfig0"`).
    pub interface: Option<String>,
}

/// Returns `true` for loopback, container, bridge, overlay, and tunnel helper
/// interfaces that should normally be skipped during SSH target discovery.
#[must_use]
pub fn is_virtual_interface(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower == "lo" {
        return true;
    }
    VIRTUAL_IFACE_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}

/// Returns `true` if `ip` is routable/usable as an SSH target address.
#[must_use]
pub fn is_usable_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !v4.is_loopback()
                && !v4.is_link_local()
                && !v4.is_unspecified()
                && !v4.is_multicast()
                && !v4.is_broadcast()
        }
        IpAddr::V6(v6) => {
            !v6.is_loopback()
                && !v6.is_unspecified()
                && !v6.is_multicast()
                && !is_ipv6_unicast_link_local(v6)
        }
    }
}

/// Returns `true` when `ip` falls inside `cidr` (supports IPv4 and IPv6).
#[must_use]
pub fn cidr_contains(cidr: &str, ip: IpAddr) -> bool {
    let Some((net_str, prefix_str)) = cidr.trim().split_once('/') else {
        return false;
    };
    let Ok(net) = net_str.trim().parse::<IpAddr>() else {
        return false;
    };
    let Ok(prefix) = prefix_str.trim().parse::<u8>() else {
        return false;
    };

    match (net, ip) {
        (IpAddr::V4(net4), IpAddr::V4(addr4)) if prefix <= 32 => {
            if prefix == 0 {
                return true;
            }
            let mask = u32::MAX << (32 - prefix);
            (u32::from(net4) & mask) == (u32::from(addr4) & mask)
        }
        (IpAddr::V6(net6), IpAddr::V6(addr6)) if prefix <= 128 => {
            if prefix == 0 {
                return true;
            }
            let mask = u128::MAX << (128 - prefix);
            (u128::from(net6) & mask) == (u128::from(addr6) & mask)
        }
        _ => false,
    }
}

/// Choose the best SSH-reachable IP address from `candidates`.
///
/// Unusable addresses are always discarded. Virtual interfaces are filtered out
/// unless explicitly matched by `preferred_iface`.
///
/// Remaining candidates are ranked deterministically:
/// 1. Matches `preferred_iface` (case-insensitive exact or prefix match).
/// 2. Matches `preferred_cidr`.
/// 3. Non-virtual interface over virtual interface.
/// 4. IPv4 (RFC1918/routable > CGNAT/Tailscale `100.64.0.0/10`) over IPv6.
/// 5. Original candidate order as tie-breaker.
#[must_use]
pub fn select_best_ip(
    candidates: &[IpCandidate],
    preferred_cidr: Option<&str>,
    preferred_iface: Option<&str>,
) -> Option<String> {
    let pref_cidr = preferred_cidr.map(str::trim).filter(|s| !s.is_empty());
    let pref_iface = preferred_iface
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    candidates
        .iter()
        .enumerate()
        .filter(|(_, c)| is_usable_ip(c.ip))
        .filter(|(_, c)| {
            let iface_matches =
                matches_preferred_iface(c.interface.as_deref(), pref_iface.as_deref());
            let virtual_nic = c.interface.as_deref().is_some_and(is_virtual_interface);
            !virtual_nic || iface_matches
        })
        .min_by_key(|(idx, c)| {
            let iface_rank =
                if matches_preferred_iface(c.interface.as_deref(), pref_iface.as_deref()) {
                    0u8
                } else {
                    1u8
                };
            let cidr_rank = match pref_cidr {
                Some(cidr) if cidr_contains(cidr, c.ip) => 0u8,
                _ => 1u8,
            };
            let virtual_rank = if c.interface.as_deref().is_some_and(is_virtual_interface) {
                1u8
            } else {
                0u8
            };
            let family_rank = ip_family_rank(c.ip);
            (iface_rank, cidr_rank, virtual_rank, family_rank, *idx)
        })
        .map(|(_, c)| c.ip.to_string())
}

/// Parse static IP candidates from Proxmox guest `/config` entries
/// (`ipconfig0`..`ipconfig9` and `net0`..`net9`).
///
/// Handles both QEMU cloud-init (`ip=10.0.0.5/24,gw=...`) and LXC network
/// configs (`name=eth0,bridge=vmbr0,ip=10.0.0.5/24,ip6=fd00::5/64`), ignoring
/// `dhcp`, `auto`, and `manual` values as well as unusable addresses.
#[must_use]
pub fn parse_cloud_init_ipconfigs(config: &serde_json::Value) -> Vec<IpCandidate> {
    let root = config
        .get("data")
        .filter(|v| v.is_object())
        .unwrap_or(config);
    let mut out = Vec::new();

    for prefix in ["ipconfig", "net"] {
        for idx in 0..=9 {
            let key = format!("{prefix}{idx}");
            let Some(raw) = root.get(&key).and_then(serde_json::Value::as_str) else {
                continue;
            };
            let mut iface_name = None;
            let mut addrs = Vec::new();

            for part in raw.split(',') {
                let Some((k, v)) = part.split_once('=') else {
                    continue;
                };
                let k_lower = k.trim().to_ascii_lowercase();
                let v_trim = v.trim();
                match k_lower.as_str() {
                    "name" if !v_trim.is_empty() => iface_name = Some(v_trim.to_owned()),
                    "ip" | "ip6" => {
                        if let Some(ip) = parse_static_ip_value(v_trim)
                            && is_usable_ip(ip)
                        {
                            addrs.push(ip);
                        }
                    }
                    _ => {}
                }
            }

            let label = iface_name.unwrap_or(key);
            for ip in addrs {
                out.push(IpCandidate {
                    ip,
                    interface: Some(label.clone()),
                });
            }
        }
    }

    out
}

fn parse_static_ip_value(raw: &str) -> Option<IpAddr> {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() || matches!(lower.as_str(), "dhcp" | "auto" | "manual") {
        return None;
    }
    let without_cidr = raw.trim().split('/').next().unwrap_or(raw);
    let without_zone = without_cidr.split('%').next().unwrap_or(without_cidr);
    without_zone.trim().parse::<IpAddr>().ok()
}

fn matches_preferred_iface(candidate: Option<&str>, preferred_lower: Option<&str>) -> bool {
    let (Some(cand), Some(pref)) = (candidate, preferred_lower) else {
        return false;
    };
    let cand_lower = cand.trim().to_ascii_lowercase();
    cand_lower == pref || cand_lower.starts_with(pref)
}

fn ip_family_rank(ip: IpAddr) -> u8 {
    match ip {
        IpAddr::V4(v4) if is_cgnat_v4(v4) => 1,
        IpAddr::V4(_) => 0,
        IpAddr::V6(_) => 2,
    }
}

fn is_cgnat_v4(v4: Ipv4Addr) -> bool {
    let octets = v4.octets();
    octets[0] == 100 && (octets[1] & 0xc0) == 64
}

fn is_ipv6_unicast_link_local(v6: Ipv6Addr) -> bool {
    (v6.segments()[0] & 0xffc0) == 0xfe80
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cand(ip: &str, iface: Option<&str>) -> IpCandidate {
        IpCandidate {
            ip: ip.parse().unwrap(),
            interface: iface.map(str::to_owned),
        }
    }

    #[test]
    fn virtual_interface_detection() {
        for name in [
            "lo",
            "Loopback Pseudo-Interface 1",
            "docker0",
            "br-abcdef1234",
            "veth123456",
            "virbr0",
            "cni0",
            "flannel.1",
            "calie1a2b3",
            "tunl0",
            "kube-ipvs0",
            "podman0",
            "cilium_host",
            "lxcbr0",
            "dummy0",
            "sit0",
            "ip6tnl0",
            "teredo",
            "isatap.local",
        ] {
            assert!(is_virtual_interface(name), "expected virtual: {name}");
        }

        for name in [
            "eth0",
            "ens18",
            "enp3s0",
            "tailscale0",
            "wg0",
            "vmbr0",
            "wlan0",
        ] {
            assert!(
                !is_virtual_interface(name),
                "expected physical/usable: {name}"
            );
        }
    }

    #[test]
    fn usable_ip_checks() {
        assert!(is_usable_ip("10.0.0.5".parse().unwrap()));
        assert!(is_usable_ip("100.64.1.2".parse().unwrap()));
        assert!(is_usable_ip("203.0.113.10".parse().unwrap()));
        assert!(is_usable_ip("fd00::5".parse().unwrap()));
        assert!(is_usable_ip("2001:db8::1".parse().unwrap()));

        assert!(!is_usable_ip("127.0.0.1".parse().unwrap()));
        assert!(!is_usable_ip("169.254.10.2".parse().unwrap()));
        assert!(!is_usable_ip("0.0.0.0".parse().unwrap()));
        assert!(!is_usable_ip("224.0.0.1".parse().unwrap()));
        assert!(!is_usable_ip("255.255.255.255".parse().unwrap()));
        assert!(!is_usable_ip("::1".parse().unwrap()));
        assert!(!is_usable_ip("::".parse().unwrap()));
        assert!(!is_usable_ip("fe80::1".parse().unwrap()));
        assert!(!is_usable_ip("ff02::1".parse().unwrap()));
    }

    #[test]
    fn cidr_matching_ipv4_and_ipv6() {
        assert!(cidr_contains("10.0.0.0/24", "10.0.0.42".parse().unwrap()));
        assert!(!cidr_contains("10.0.0.0/24", "10.0.1.42".parse().unwrap()));
        assert!(cidr_contains(
            "100.64.0.0/10",
            "100.100.5.1".parse().unwrap()
        ));
        assert!(!cidr_contains(
            "100.64.0.0/10",
            "100.128.0.1".parse().unwrap()
        ));
        assert!(cidr_contains("0.0.0.0/0", "192.0.2.1".parse().unwrap()));

        assert!(cidr_contains("fd00::/16", "fd00:1::42".parse().unwrap()));
        assert!(!cidr_contains("fd00::/16", "fd01::42".parse().unwrap()));
        assert!(cidr_contains("::/0", "2001:db8::1".parse().unwrap()));

        assert!(!cidr_contains("10.0.0.0/24", "fd00::1".parse().unwrap()));
        assert!(!cidr_contains("10.0.0.0/33", "10.0.0.1".parse().unwrap()));
        assert!(!cidr_contains("not-a-cidr", "10.0.0.1".parse().unwrap()));
    }

    #[test]
    fn select_best_ip_filters_and_ranks() {
        let candidates = vec![
            cand("127.0.0.1", Some("lo")),
            cand("172.17.0.1", Some("docker0")),
            cand("fe80::1", Some("eth0")),
            cand("fd00::10", Some("eth0")),
            cand("100.64.10.5", Some("tailscale0")),
            cand("10.20.30.40", Some("ens18")),
        ];

        assert_eq!(
            select_best_ip(&candidates, None, None).as_deref(),
            Some("10.20.30.40")
        );
        assert_eq!(
            select_best_ip(&candidates, Some("100.64.0.0/10"), None).as_deref(),
            Some("100.64.10.5")
        );
        assert_eq!(
            select_best_ip(&candidates, None, Some("docker")).as_deref(),
            Some("172.17.0.1")
        );
        assert_eq!(
            select_best_ip(&candidates, None, Some("tailscale0")).as_deref(),
            Some("100.64.10.5")
        );
        // Without explicit preferred_iface, only docker0 yields None.
        let docker_only = vec![cand("172.17.0.1", Some("docker0"))];
        assert_eq!(select_best_ip(&docker_only, None, None), None);
    }

    #[test]
    fn parse_cloud_init_ipconfigs_qemu_and_lxc() {
        let cfg = json!({
            "data": {
                "ipconfig0": "ip=10.10.0.50/24,gw=10.10.0.1",
                "ipconfig1": "ip=dhcp,ip6=auto",
                "ipconfig2": "ip6=2001:db8::50/64",
                "net0": "name=eth0,bridge=vmbr0,ip=192.168.1.25/24,ip6=fe80::1/64,gw=192.168.1.1",
                "net1": "name=eth1,bridge=vmbr1,ip=manual"
            }
        });

        let parsed = parse_cloud_init_ipconfigs(&cfg);
        assert_eq!(
            parsed,
            vec![
                cand("10.10.0.50", Some("ipconfig0")),
                cand("2001:db8::50", Some("ipconfig2")),
                cand("192.168.1.25", Some("eth0")),
            ]
        );
    }
}
