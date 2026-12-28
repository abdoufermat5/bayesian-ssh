use super::ParsedHost;
use std::collections::HashMap;

/// How a host reaches its target, derived from `ProxyJump`/`ProxyCommand`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum BastionRoute {
    /// Nothing configured: keep whatever default applies.
    Unset,
    /// Explicitly direct (`ProxyJump none`).
    Direct,
    /// Jump through one bastion. `bastion` is `host` or `host:port` (the form
    /// accepted by `ssh -J user@bastion`), `user` is the bastion login if known.
    Hop {
        bastion: String,
        user: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResolvedBastion {
    pub route: BastionRoute,
    pub warnings: Vec<String>,
}

/// A parsed `[user@]host[:port]` jump specification.
pub(super) struct Hop {
    pub(super) host: String,
    pub(super) user: Option<String>,
    pub(super) port: Option<u16>,
}

pub(super) fn parse_port(port: &str) -> Option<u16> {
    port.parse::<u16>().ok().filter(|&p| p != 0)
}

pub(super) fn parse_hop(spec: &str) -> Option<Hop> {
    let spec = spec.trim();
    let spec = spec.strip_prefix("ssh://").unwrap_or(spec);
    let spec = spec.strip_suffix('/').unwrap_or(spec);
    let (user, rest) = match spec.rsplit_once('@') {
        Some((u, r)) if !u.is_empty() => (Some(u.to_string()), r),
        Some(_) => return None,
        None => (None, spec),
    };
    let (host, port) = if let Some(inner) = rest.strip_prefix('[') {
        // Bracketed IPv6 literal, optionally followed by `:port`.
        let (addr, tail) = inner.split_once(']')?;
        let port = match tail.strip_prefix(':') {
            Some(p) => Some(parse_port(p)?),
            None if tail.is_empty() => None,
            None => return None,
        };
        (format!("[{addr}]"), port)
    } else {
        match rest.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), Some(parse_port(p)?)),
            None => (rest.to_string(), None),
        }
    };
    if host.is_empty() {
        return None;
    }
    Some(Hop { host, user, port })
}

/// Extract the jump host from `ssh [-q] -W %h:%p [user@]host`, the usual
/// ProxyCommand spelling of ProxyJump. Any other option (`-o`, `-p`, `-i`,
/// ...) or command is not mapped.
fn proxy_command_target(command: &str) -> Option<&str> {
    let mut tokens = command.split_whitespace();
    if tokens.next()? != "ssh" {
        return None;
    }
    let mut forward = false;
    let mut target = None;
    while let Some(token) = tokens.next() {
        match token {
            "-q" => {}
            "-W" => {
                if tokens.next()? != "%h:%p" {
                    return None;
                }
                forward = true;
            }
            "-W%h:%p" => forward = true,
            t if t.starts_with('-') || target.is_some() => return None,
            t => target = Some(t),
        }
    }
    target.filter(|_| forward)
}

/// Index parsed SSH config hosts by alias (first match wins, matching OpenSSH).
pub(crate) fn index_hosts(all: &[ParsedHost]) -> HashMap<&str, &ParsedHost> {
    let mut index = HashMap::with_capacity(all.len());
    for host in all {
        index.entry(host.alias.as_str()).or_insert(host);
    }
    index
}

/// Work out the bastion for `host` from its `ProxyJump` (or, failing that, a
/// `ssh -W %h:%p` `ProxyCommand`). A jump host that is itself an alias in
/// `all` is resolved to its HostName/User/Port; explicit `user@`/`:port` in
/// the jump spec win over the alias. Only one hop is supported: for a chain
/// the first hop is kept and a warning names the rest.
pub(crate) fn resolve_bastion(all: &[ParsedHost], host: &ParsedHost) -> ResolvedBastion {
    resolve_bastion_lookup(|alias| all.iter().find(|h| h.alias == alias), host)
}

/// Same as [`resolve_bastion`], but looks up jump aliases in `O(1)` using a
/// prebuilt [`index_hosts`] map instead of scanning `all` linearly per host.
pub(crate) fn resolve_bastion_with_index(
    index: &HashMap<&str, &ParsedHost>,
    host: &ParsedHost,
) -> ResolvedBastion {
    resolve_bastion_lookup(|alias| index.get(alias).copied(), host)
}

fn resolve_bastion_lookup<'a>(
    lookup: impl FnOnce(&str) -> Option<&'a ParsedHost>,
    host: &ParsedHost,
) -> ResolvedBastion {
    let mut warnings = Vec::new();
    let unset = |warnings| ResolvedBastion {
        route: BastionRoute::Unset,
        warnings,
    };

    let (spec, source) = match (&host.proxy_jump, &host.proxy_command) {
        (Some(pj), _) => (pj.clone(), "ProxyJump"),
        (None, Some(pc)) => match proxy_command_target(pc) {
            Some(target) => (target.to_string(), "ProxyCommand"),
            None => {
                warnings.push(format!(
                    "ProxyCommand '{pc}' is not imported (only 'ssh -W %h:%p <host>' is \
                     supported); set a bastion with 'bssh edit'"
                ));
                return unset(warnings);
            }
        },
        (None, None) => return unset(warnings),
    };

    if spec.trim().eq_ignore_ascii_case("none") {
        return ResolvedBastion {
            route: BastionRoute::Direct,
            warnings,
        };
    }

    let mut hops = spec.split(',').map(str::trim).filter(|h| !h.is_empty());
    let Some(first) = hops.next() else {
        return unset(warnings);
    };
    let rest: Vec<&str> = hops.collect();
    if !rest.is_empty() {
        warnings.push(format!(
            "{source} chain '{spec}' has several hops but only one bastion is supported: \
             using '{first}', ignoring {}",
            rest.join(", ")
        ));
    }

    let Some(hop) = parse_hop(first) else {
        warnings.push(format!(
            "{source} '{first}' could not be parsed; no bastion set"
        ));
        return unset(warnings);
    };

    let alias = lookup(&hop.host);
    let real_host = alias
        .and_then(|a| a.hostname.clone())
        .unwrap_or_else(|| hop.host.clone());
    let user = hop.user.or_else(|| alias.and_then(|a| a.user.clone()));
    let port = hop.port.or_else(|| alias.and_then(|a| a.port));
    let bastion = match port {
        Some(p) if p != 22 => format!("{real_host}:{p}"),
        _ => real_host,
    };

    ResolvedBastion {
        route: BastionRoute::Hop { bastion, user },
        warnings,
    }
}
