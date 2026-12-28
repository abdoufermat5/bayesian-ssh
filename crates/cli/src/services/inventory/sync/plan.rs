use super::SyncPlan;
use crate::models::{Connection, DiscoveredHost, ProviderMeta, Source, SourceKind};
use crate::services::inventory::config_str;
use chrono::Utc;
use std::collections::{HashMap, HashSet};

/// Diff the hosts currently reported by an inventory against the connections
/// already owned by the source.
///
/// Hosts are matched only by `external_id`, so a changed IP updates the same
/// connection instead of creating a duplicate. Names are assigned once, when a
/// host is first seen, and never renamed afterwards.
pub fn plan(
    discovered: &[DiscoveredHost],
    existing_for_source: &[Connection],
    taken_names: &HashSet<String>,
    source: &Source,
) -> SyncPlan {
    let mut plan = SyncPlan::default();
    let now = Utc::now();
    let source_name = source.name.as_str();
    let source_bastion = config_str(&source.config, "bastion");
    let source_bastion_user = config_str(&source.config, "bastion_user");

    let mut used_names: HashSet<String> = taken_names.clone();
    used_names.extend(existing_for_source.iter().map(|c| c.name.clone()));

    let mut existing_by_ext: HashMap<&str, &Connection> =
        HashMap::with_capacity(existing_for_source.len());
    for c in existing_for_source {
        if let Some(ext_id) = c.external_id.as_deref() {
            existing_by_ext.entry(ext_id).or_insert(c);
        }
    }

    let mut matched: HashSet<String> = HashSet::new();
    let mut seen: HashSet<String> = HashSet::new();

    for host in discovered {
        if !seen.insert(host.external_id.clone()) {
            plan.duplicates.push(host.external_id.clone());
            continue;
        }

        if let Some(existing) = match_existing(
            source,
            &host.external_id,
            &existing_by_ext,
            existing_for_source,
            &matched,
        ) {
            if let Some(ext_id) = existing.external_id.as_deref() {
                matched.insert(ext_id.to_string());
            }
            matched.insert(host.external_id.clone());

            let updated = compute_updated_connection(
                existing,
                host,
                source,
                source_bastion.as_deref(),
                source_bastion_user.as_deref(),
            );

            let changed = updated.external_id != existing.external_id
                || updated.host != existing.host
                || updated.port != existing.port
                || updated.user != existing.user
                || updated.key_path != existing.key_path
                || updated.bastion != existing.bastion
                || updated.bastion_user != existing.bastion_user
                || updated.use_kerberos != existing.use_kerberos
                || updated.tags != existing.tags
                || updated.console_uri != existing.console_uri
                || updated.provider_meta != existing.provider_meta;
            // Provider values reach the ssh argv, so an update must pass the
            // same validation as a new host.
            if changed {
                match updated.validate() {
                    Ok(()) => plan.update.push((existing.clone(), host.clone())),
                    Err(reason) => plan
                        .invalid
                        .push((existing.name.clone(), reason.to_string())),
                }
            }
            if existing.stale_since.is_some() {
                let mut refreshed = existing.clone();
                refreshed.stale_since = None;
                plan.unstale.push(refreshed);
            }
            continue;
        }

        matched.insert(host.external_id.clone());

        let base = if host.name.trim().is_empty() {
            host.external_id.clone()
        } else {
            host.name.clone()
        };
        let name = unique_name(&base, source_name, &used_names);
        let mut planned = host.clone();
        if name != base {
            plan.renamed.push((base.clone(), name.clone()));
            planned.name = name.clone();
        }

        let probe_bastion = effective_jump_via_hypervisor(source, None, host)
            .or_else(|| host.bastion.clone())
            .or_else(|| source_bastion.clone());
        let probe = Connection {
            key_path: host.key_path.clone(),
            bastion: probe_bastion,
            bastion_user: host
                .bastion_user
                .clone()
                .or_else(|| source_bastion_user.clone()),
            use_kerberos: host.use_kerberos,
            console_uri: host.console_uri.clone(),
            provider_meta: host.provider_meta.clone(),
            ..Connection::new(
                name.clone(),
                host.host.clone(),
                host.user.clone().unwrap_or_else(|| "inventory".to_string()),
                host.port.unwrap_or(22),
            )
        };
        if let Err(reason) = probe.validate() {
            plan.invalid.push((name, reason.to_string()));
            continue;
        }
        used_names.insert(name);

        plan.add.push(planned);
    }

    for existing in existing_for_source {
        if existing
            .external_id
            .as_deref()
            .map(|id| !matched.contains(id))
            .unwrap_or(false)
            && existing.stale_since.is_none()
        {
            let mut stale = existing.clone();
            stale.stale_since = Some(now);
            plan.mark_stale.push(stale);
        }
    }

    plan
}

fn match_existing<'a>(
    source: &Source,
    ext_id: &str,
    existing_by_ext: &HashMap<&'a str, &'a Connection>,
    existing_for_source: &'a [Connection],
    matched: &HashSet<String>,
) -> Option<&'a Connection> {
    if let Some(&exact) = existing_by_ext.get(ext_id) {
        return Some(exact);
    }
    // Transparent Proxmox external_id migration: `<old_node>:<kind>:<vmid>` -> `<kind>:<vmid>`.
    if source.kind == SourceKind::Proxmox
        && (ext_id.starts_with("qemu:") || ext_id.starts_with("lxc:"))
    {
        let suffix = format!(":{ext_id}");
        return existing_for_source.iter().find(|c| {
            c.external_id
                .as_deref()
                .is_some_and(|e| e.ends_with(&suffix) && !matched.contains(e))
        });
    }
    None
}

pub(super) fn effective_jump_via_hypervisor(
    source: &Source,
    existing: Option<&Connection>,
    host: &DiscoveredHost,
) -> Option<String> {
    let meta = host.provider_meta.as_ref()?;
    let node_host = meta.node_host.as_deref().filter(|s| !s.trim().is_empty())?;
    let is_hypervisor = matches!(meta.resource_kind.as_deref(), Some("node" | "esxi"));
    if is_hypervisor {
        return None;
    }
    let source_jump = source
        .config
        .get("jump_via_hypervisor")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let existing_override_jump = existing.is_some_and(|e| {
        e.is_overridden("jump_via_hypervisor")
            && e.provider_meta
                .as_ref()
                .is_some_and(|m| m.jump_via_hypervisor)
    });
    if !(source_jump || meta.jump_via_hypervisor || existing_override_jump) {
        return None;
    }
    if existing.is_some_and(|e| e.is_overridden("bastion")) {
        return None;
    }
    Some(node_host.to_string())
}

fn merged_provider_meta(existing: &Connection, host: &DiscoveredHost) -> Option<ProviderMeta> {
    let preserve_jump = existing.is_overridden("jump_via_hypervisor")
        && existing
            .provider_meta
            .as_ref()
            .is_some_and(|m| m.jump_via_hypervisor);
    match host.provider_meta.clone() {
        Some(mut meta) => {
            if preserve_jump {
                meta.jump_via_hypervisor = true;
            }
            Some(meta)
        }
        None if preserve_jump => existing.provider_meta.clone(),
        None => None,
    }
}

pub(super) fn compute_updated_connection(
    existing: &Connection,
    host: &DiscoveredHost,
    source: &Source,
    source_bastion: Option<&str>,
    source_bastion_user: Option<&str>,
) -> Connection {
    let mut updated = existing.clone();
    updated.external_id = Some(host.external_id.clone());

    for tag in &host.tags {
        if let Some(tag) = Connection::normalize_tag(tag)
            && !updated.tags.contains(&tag)
        {
            updated.tags.push(tag);
        }
    }

    if source.kind == SourceKind::Team {
        // A team vault is authoritative for routing: overrides do not apply.
        updated.host = host.host.clone();
        if let Some(port) = host.port {
            updated.port = port;
        }
        if let Some(user) = &host.user {
            updated.user = user.clone();
        }
        if let Some(key) = &host.key_path {
            updated.key_path = Some(key.clone());
        }
        updated.bastion = host.bastion.clone();
        updated.bastion_user = host.bastion_user.clone();
        updated.use_kerberos = host.use_kerberos;
        updated.console_uri = host.console_uri.clone();
        updated.provider_meta = host.provider_meta.clone();
        return updated;
    }

    if !existing.is_overridden("host") {
        updated.host = host.host.clone();
    }
    if !existing.is_overridden("port")
        && let Some(port) = host.port
    {
        updated.port = port;
    }
    if !existing.is_overridden("user")
        && let Some(user) = &host.user
    {
        updated.user = user.clone();
    }
    if !existing.is_overridden("key_path")
        && let Some(key) = &host.key_path
    {
        updated.key_path = Some(key.clone());
    }
    if !existing.is_overridden("use_kerberos") && host.use_kerberos {
        updated.use_kerberos = true;
    }

    if !existing.is_overridden("bastion") {
        if let Some(node_ip) = effective_jump_via_hypervisor(source, Some(existing), host) {
            updated.bastion = Some(node_ip);
            if !existing.is_overridden("bastion_user") {
                if host.bastion_user.is_some() {
                    updated.bastion_user = host.bastion_user.clone();
                } else if let Some(bu) = source_bastion_user {
                    updated.bastion_user = Some(bu.to_string());
                }
            }
        } else if host.bastion.is_some() {
            updated.bastion = host.bastion.clone();
            if !existing.is_overridden("bastion_user") {
                updated.bastion_user = host.bastion_user.clone();
            }
        } else if let Some(b) = source_bastion {
            updated.bastion = Some(b.to_string());
            if !existing.is_overridden("bastion_user") {
                updated.bastion_user = source_bastion_user.map(ToOwned::to_owned);
            }
        }
    } else if !existing.is_overridden("bastion_user") {
        if host.bastion_user.is_some() {
            updated.bastion_user = host.bastion_user.clone();
        } else if let Some(bu) = source_bastion_user {
            updated.bastion_user = Some(bu.to_string());
        }
    }

    updated.console_uri = host.console_uri.clone();
    updated.provider_meta = merged_provider_meta(existing, host);
    updated
}

fn unique_name(base: &str, source_name: &str, used: &HashSet<String>) -> String {
    if !used.contains(base) {
        return base.to_string();
    }
    let scoped = format!("{}@{}", base, source_name);
    if !used.contains(&scoped) {
        return scoped;
    }
    let mut suffix = 2;
    loop {
        let candidate = format!("{}-{}", scoped, suffix);
        if !used.contains(&candidate) {
            return candidate;
        }
        suffix += 1;
    }
}
