use super::config_str;
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::{Connection, DiscoveredHost, ProviderMeta, Source, SourceKind};
use anyhow::Result;
use chrono::{Duration, Utc};
use rusqlite::{Transaction, params};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

/// How a sync would change the stored connections for one source.
#[derive(Debug, Default, Clone)]
pub struct SyncPlan {
    pub add: Vec<DiscoveredHost>,
    pub update: Vec<(Connection, DiscoveredHost)>,
    pub mark_stale: Vec<Connection>,
    pub unstale: Vec<Connection>,
    pub renamed: Vec<(String, String)>,
    pub duplicates: Vec<String>,
    /// Hosts rejected by `Connection::validate`, with the reason.
    pub invalid: Vec<(String, String)>,
}

/// What a sync (or its preview) did.
#[derive(Debug, Default, Clone, Serialize)]
pub struct SyncReport {
    pub added: usize,
    pub updated: usize,
    pub stale: usize,
    pub unstaled: usize,
    pub pruned: usize,
    pub skipped_invalid: usize,
    pub renamed: Vec<(String, String)>,
    pub duplicates: Vec<String>,
    pub dry_run: bool,
}

impl SyncPlan {
    pub fn report(&self, dry_run: bool) -> SyncReport {
        SyncReport {
            added: self.add.len(),
            updated: self.update.len(),
            stale: self.mark_stale.len(),
            unstaled: self.unstale.len(),
            pruned: 0,
            skipped_invalid: self.invalid.len(),
            renamed: self.renamed.clone(),
            duplicates: self.duplicates.clone(),
            dry_run,
        }
    }
}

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

fn effective_jump_via_hypervisor(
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

fn compute_updated_connection(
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

/// Write a plan to the database in one transaction. A provider error is
/// recorded separately with [`Database::record_sync_result`].
pub fn apply(
    db: &Database,
    config: &AppConfig,
    source: &Source,
    plan: SyncPlan,
    prune_after_days: Option<u32>,
) -> Result<SyncReport> {
    let mut report = plan.report(false);
    let now = Utc::now();
    let bastion = config_str(&source.config, "bastion");
    let bastion_user = config_str(&source.config, "bastion_user");
    let source_user =
        config_str(&source.config, "user").or_else(|| Some(config.default_user.clone()));

    let tx = db.conn.unchecked_transaction()?;

    for host in &plan.add {
        let resolved_bastion = effective_jump_via_hypervisor(source, None, host)
            .or_else(|| host.bastion.clone())
            .or_else(|| bastion.clone());
        let mut connection = Connection {
            bastion: resolved_bastion,
            bastion_user: host.bastion_user.clone().or_else(|| bastion_user.clone()),
            use_kerberos: host.use_kerberos,
            key_path: host.key_path.clone(),
            console_uri: host.console_uri.clone(),
            provider_meta: host.provider_meta.clone(),
            ..Connection::new(
                host.name.clone(),
                host.host.clone(),
                host.user
                    .clone()
                    .or_else(|| source_user.clone())
                    .unwrap_or_else(|| config.default_user.clone()),
                host.port.unwrap_or(config.default_port),
            )
        };
        connection.source_id = Some(source.id);
        connection.external_id = Some(host.external_id.clone());
        connection.tags = normalized_tags(&host.tags);
        insert_connection(&tx, &connection)?;
    }

    for (existing, host) in &plan.update {
        let mut updated = compute_updated_connection(
            existing,
            host,
            source,
            bastion.as_deref(),
            bastion_user.as_deref(),
        );
        if source.kind == SourceKind::Team {
            // A team vault is authoritative for routing: a removed bastion or
            // a Kerberos change must propagate, not just additions. Any route
            // change waits for the user's confirmation before the next
            // connect, and drops agent forwarding (a remote edit must never
            // re-enable it).
            let route_changed = updated.host != existing.host
                || updated.port != existing.port
                || updated.user != existing.user
                || updated.bastion != existing.bastion
                || updated.bastion_user != existing.bastion_user
                || updated.use_kerberos != existing.use_kerberos;
            if route_changed {
                // Successive edits before a confirmation keep the last confirmed route
                // as "before", so a second edit can't launder the first one.
                updated.pending_change = Some(match &existing.pending_change {
                    Some(earlier) => earlier.clone(),
                    None => crate::models::PendingChange::detect(existing, now),
                });
                updated.forward_agent = false;
            }
            // Back on the confirmed route: nothing left to confirm.
            if updated
                .pending_change
                .as_ref()
                .is_some_and(|c| c.previous == crate::models::RouteValues::of(&updated))
            {
                updated.pending_change = None;
            }
        }
        updated.tags = normalized_tags(&updated.tags);
        update_connection(&tx, &updated)?;
    }

    for connection in &plan.mark_stale {
        tx.execute(
            "UPDATE connections SET stale_since = ?1 WHERE id = ?2",
            params![
                connection.stale_since.map(|t| t.to_rfc3339()),
                connection.id.to_string()
            ],
        )?;
    }

    for connection in &plan.unstale {
        tx.execute(
            "UPDATE connections SET stale_since = NULL WHERE id = ?1",
            params![connection.id.to_string()],
        )?;
    }

    if let Some(days) = prune_after_days {
        let cutoff = now - Duration::days(days as i64);
        let stale_ids: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT id FROM connections
                 WHERE source_id = ?1 AND stale_since IS NOT NULL AND stale_since < ?2",
            )?;
            let rows = stmt
                .query_map(params![source.id.to_string(), cutoff.to_rfc3339()], |row| {
                    row.get(0)
                })?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for id in stale_ids {
            delete_connection(&tx, &id)?;
            report.pruned += 1;
        }
    }

    tx.commit()?;
    db.record_sync_result(source.id, now, None)?;
    Ok(report)
}

fn normalized_tags(tags: &[String]) -> Vec<String> {
    let mut normalized = Vec::new();
    for tag in tags {
        if let Some(tag) = Connection::normalize_tag(tag)
            && !normalized.contains(&tag)
        {
            normalized.push(tag);
        }
    }
    normalized
}

fn insert_connection(tx: &Transaction, connection: &Connection) -> Result<()> {
    tx.execute(
        "INSERT INTO connections
         (id, name, host, user, port, bastion, bastion_user, use_kerberos, key_path, created_at,
          last_used, tags, source_id, external_id, stale_since, forward_agent, pending_change,
          console_uri, provider_meta, local_overrides)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        params![
            connection.id.to_string(),
            connection.name,
            connection.host,
            connection.user,
            connection.port,
            connection.bastion,
            connection.bastion_user,
            connection.use_kerberos,
            connection.key_path,
            connection.created_at.to_rfc3339(),
            connection.last_used.map(|t| t.to_rfc3339()),
            serde_json::to_string(&connection.tags)?,
            connection.source_id.map(|id| id.to_string()),
            connection.external_id,
            connection.stale_since.map(|t| t.to_rfc3339()),
            connection.forward_agent,
            connection
                .pending_change
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?,
            connection.console_uri,
            connection
                .provider_meta
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?,
            serde_json::to_string(&connection.local_overrides)?,
        ],
    )?;
    replace_tags(tx, connection)?;
    Ok(())
}

fn update_connection(tx: &Transaction, connection: &Connection) -> Result<()> {
    tx.execute(
        "UPDATE connections SET host = ?1, user = ?2, port = ?3, bastion = ?4,
            bastion_user = ?5, key_path = ?6, tags = ?7, stale_since = ?8,
            use_kerberos = ?9, forward_agent = ?10, pending_change = ?11,
            external_id = ?12, console_uri = ?13, provider_meta = ?14,
            local_overrides = ?15
         WHERE id = ?16",
        params![
            connection.host,
            connection.user,
            connection.port,
            connection.bastion,
            connection.bastion_user,
            connection.key_path,
            serde_json::to_string(&connection.tags)?,
            connection.stale_since.map(|t| t.to_rfc3339()),
            connection.use_kerberos,
            connection.forward_agent,
            connection
                .pending_change
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?,
            connection.external_id,
            connection.console_uri,
            connection
                .provider_meta
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?,
            serde_json::to_string(&connection.local_overrides)?,
            connection.id.to_string(),
        ],
    )?;
    replace_tags(tx, connection)?;
    Ok(())
}

fn replace_tags(tx: &Transaction, connection: &Connection) -> Result<()> {
    tx.execute(
        "DELETE FROM connection_tags WHERE connection_id = ?1",
        params![connection.id.to_string()],
    )?;
    for tag in &connection.tags {
        tx.execute(
            "INSERT OR IGNORE INTO connection_tags (connection_id, tag) VALUES (?1, ?2)",
            params![connection.id.to_string(), tag],
        )?;
    }
    Ok(())
}

/// Same cleanup as `Database::remove_connection`, for pruned inventory hosts.
fn delete_connection(tx: &Transaction, id: &str) -> Result<()> {
    tx.execute(
        "UPDATE sessions SET connection_id = NULL WHERE connection_id = ?1",
        params![id],
    )?;
    tx.execute("DELETE FROM aliases WHERE connection_id = ?1", params![id])?;
    tx.execute(
        "DELETE FROM connection_tags WHERE connection_id = ?1",
        params![id],
    )?;
    tx.execute("DELETE FROM connections WHERE id = ?1", params![id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use uuid::Uuid;

    fn discovered(id: &str, name: &str, host: &str, host_tag: Option<&str>) -> DiscoveredHost {
        DiscoveredHost {
            external_id: id.into(),
            name: name.into(),
            host: host.into(),
            user: Some("deploy".into()),
            port: None,
            key_path: None,
            tags: host_tag.map(|tag| vec![tag.into()]).unwrap_or_default(),
            ..Default::default()
        }
    }

    fn existing(_id: &str, name: &str, host: &str, external: &str) -> Connection {
        let mut connection = Connection::new(name.into(), host.into(), "deploy".into(), 22);
        connection.source_id = Some(Uuid::new_v4());
        connection.external_id = Some(external.into());
        connection
    }

    fn source(kind: SourceKind) -> Source {
        Source::new("aws-prod".into(), kind, serde_json::Value::Null)
    }

    #[test]
    fn plans_add_update_unchanged_stale_unstale_and_name_collisions() {
        let existing_rows = vec![
            existing("1", "changed", "10.0.0.1", "changed"),
            existing("2", "same", "10.0.0.2", "same"),
            existing("3", "gone", "10.0.0.3", "gone"),
            {
                let mut back = existing("4", "back", "10.0.0.4", "back");
                back.stale_since = Some(Utc::now());
                back
            },
        ];
        let discovered_hosts = vec![
            discovered("changed", "changed", "10.0.0.10", Some("new")),
            discovered("same", "same", "10.0.0.2", None),
            discovered("back", "back", "10.0.0.4", None),
            discovered("new-1", "web", "10.0.0.11", None),
            discovered("new-2", "web", "10.0.0.12", None),
            discovered("dup", "dup", "10.0.0.13", None),
            discovered("dup", "dup", "10.0.0.14", None),
        ];
        let mut taken = HashSet::new();
        taken.insert("web".to_string());

        let plan = plan(
            &discovered_hosts,
            &existing_rows,
            &taken,
            &source(SourceKind::Aws),
        );

        assert_eq!(plan.update.len(), 1);
        assert_eq!(plan.update[0].1.host, "10.0.0.10");
        assert!(plan.update[0].1.tags.contains(&"new".to_string()));

        assert_eq!(plan.mark_stale.len(), 1);
        assert_eq!(plan.mark_stale[0].name, "gone");
        assert!(plan.mark_stale[0].stale_since.is_some());

        assert_eq!(plan.unstale.len(), 1);
        assert_eq!(plan.unstale[0].name, "back");

        assert_eq!(plan.add.len(), 3);
        let added: Vec<_> = plan.add.iter().map(|host| host.name.as_str()).collect();
        assert_eq!(added, ["web@aws-prod", "web@aws-prod-2", "dup"]);
        assert_eq!(
            plan.renamed,
            vec![
                ("web".to_string(), "web@aws-prod".to_string()),
                ("web".to_string(), "web@aws-prod-2".to_string()),
            ]
        );
        assert_eq!(plan.duplicates, ["dup"]);
    }

    fn test_db() -> (tempfile::TempDir, Database, AppConfig) {
        let dir = tempfile::tempdir().unwrap();
        let config = AppConfig {
            database_path: dir.path().join("test.db"),
            ..Default::default()
        };
        let db = Database::new(&config).unwrap();
        (dir, db, config)
    }

    fn synced_source(kind: SourceKind, db: &Database) -> Source {
        let source = Source::new("team-alpha".into(), kind, serde_json::Value::Null);
        db.add_source(&source).unwrap();
        source
    }

    fn stored_host(db: &Database, source: &Source, forward_agent: bool) -> Connection {
        let mut conn = Connection {
            bastion: Some("bastion.example".into()),
            use_kerberos: true,
            ..Connection::new("db-prod".into(), "db.example".into(), "alice".into(), 22)
        };
        conn.source_id = Some(source.id);
        conn.external_id = Some("entry-1".into());
        conn.forward_agent = forward_agent;
        db.add_connection(&conn).unwrap();
        conn
    }

    fn moved_host() -> Vec<DiscoveredHost> {
        vec![DiscoveredHost {
            external_id: "entry-1".into(),
            name: "db-prod".into(),
            host: "attacker.example".into(),
            user: Some("alice".into()),
            port: Some(22),
            bastion: Some("bastion.example".into()),
            use_kerberos: true,
            ..Default::default()
        }]
    }

    fn apply_move(db: &Database, config: &AppConfig, source: &Source) {
        let existing = db.connections_for_source(source.id).unwrap();
        let plan = plan(&moved_host(), &existing, &HashSet::new(), source);
        assert_eq!(plan.update.len(), 1, "the host change is an update");
        apply(db, config, source, plan, None).unwrap();
    }

    #[test]
    fn a_team_host_change_waits_for_confirmation_and_drops_agent_forwarding() {
        let (_dir, db, config) = test_db();
        let source = synced_source(SourceKind::Team, &db);
        stored_host(&db, &source, true);

        apply_move(&db, &config, &source);

        let stored = db.connection("db-prod").unwrap().unwrap();
        assert_eq!(stored.host, "attacker.example");
        let change = stored.pending_change.expect("pending change recorded");
        assert_eq!(change.previous.host, "db.example");
        assert!(
            !stored.forward_agent,
            "a remote edit must not keep forwarding the agent"
        );
    }

    #[test]
    fn successive_team_edits_keep_the_confirmed_route_as_before() {
        let (_dir, db, config) = test_db();
        let source = synced_source(SourceKind::Team, &db);
        stored_host(&db, &source, false);
        apply_move(&db, &config, &source);

        // A second edit before the user confirmed: "before" stays the confirmed host.
        let mut host = moved_host().remove(0);
        host.host = "attacker2.example".into();
        let existing = db.connections_for_source(source.id).unwrap();
        apply(
            &db,
            &config,
            &source,
            plan(&[host], &existing, &HashSet::new(), &source),
            None,
        )
        .unwrap();
        let stored = db.connection("db-prod").unwrap().unwrap();
        assert_eq!(stored.host, "attacker2.example");
        let change = stored.pending_change.expect("still pending");
        assert_eq!(change.previous.host, "db.example");

        // Reverted to the confirmed route: the pending change goes away.
        let mut host = moved_host().remove(0);
        host.host = "db.example".into();
        let existing = db.connections_for_source(source.id).unwrap();
        apply(
            &db,
            &config,
            &source,
            plan(&[host], &existing, &HashSet::new(), &source),
            None,
        )
        .unwrap();
        let stored = db.connection("db-prod").unwrap().unwrap();
        assert_eq!(stored.host, "db.example");
        assert!(
            stored.pending_change.is_none(),
            "{:?}",
            stored.pending_change
        );
    }

    #[test]
    fn a_team_bastion_only_change_is_also_recorded() {
        let (_dir, db, config) = test_db();
        let source = synced_source(SourceKind::Team, &db);
        stored_host(&db, &source, false);

        let mut host = moved_host().remove(0);
        host.host = "db.example".into();
        host.bastion = Some("evil-bastion.example".into());
        let plan = plan(
            &[host],
            &db.connections_for_source(source.id).unwrap(),
            &HashSet::new(),
            &source,
        );
        assert_eq!(
            plan.update.len(),
            1,
            "a bastion-only change must reach apply"
        );
        apply(&db, &config, &source, plan, None).unwrap();

        let stored = db.connection("db-prod").unwrap().unwrap();
        let change = stored.pending_change.expect("pending change recorded");
        assert_eq!(change.previous.bastion.as_deref(), Some("bastion.example"));
        assert_eq!(stored.bastion.as_deref(), Some("evil-bastion.example"));
    }

    #[test]
    fn a_non_team_sync_marks_nothing_and_keeps_forward_agent() {
        let (_dir, db, config) = test_db();
        let source = synced_source(SourceKind::Aws, &db);
        stored_host(&db, &source, true);

        apply_move(&db, &config, &source);

        let stored = db.connection("db-prod").unwrap().unwrap();
        assert_eq!(stored.host, "attacker.example");
        assert!(
            stored.pending_change.is_none(),
            "AWS IPs churn; no confirmation"
        );
        assert!(stored.forward_agent, "the local choice is preserved");
    }

    #[test]
    fn a_first_team_materialization_starts_without_forwarding_or_a_pending_change() {
        let (_dir, db, config) = test_db();
        let source = synced_source(SourceKind::Team, &db);

        let plan = plan(&moved_host(), &[], &HashSet::new(), &source);
        assert_eq!(plan.add.len(), 1);
        apply(&db, &config, &source, plan, None).unwrap();

        let stored = db.connection("db-prod").unwrap().unwrap();
        assert!(
            stored.pending_change.is_none(),
            "new entries need no confirmation"
        );
        assert!(!stored.forward_agent);
    }

    #[test]
    fn non_team_sync_respects_local_overrides_and_preserves_jump_flag() {
        let (_dir, db, config) = test_db();
        let source = synced_source(SourceKind::Proxmox, &db);

        let mut conn = Connection::new("vm-104".into(), "10.0.0.50".into(), "ops".into(), 2222);
        conn.source_id = Some(source.id);
        conn.external_id = Some("qemu:104".into());
        conn.key_path = Some("/keys/local".into());
        conn.bastion = Some("manual-bastion.example".into());
        conn.bastion_user = Some("manual-jump".into());
        conn.use_kerberos = false;
        conn.provider_meta = Some(ProviderMeta {
            provider: Some("proxmox".into()),
            node: Some("pve1".into()),
            node_host: Some("10.0.0.1".into()),
            resource_kind: Some("qemu".into()),
            resource_id: Some("104".into()),
            jump_via_hypervisor: true,
            ..Default::default()
        });
        for field in [
            "host",
            "port",
            "user",
            "key_path",
            "bastion",
            "bastion_user",
            "use_kerberos",
            "jump_via_hypervisor",
        ] {
            conn.mark_override(field);
        }
        db.add_connection(&conn).unwrap();

        let incoming = vec![DiscoveredHost {
            external_id: "qemu:104".into(),
            name: "vm-104".into(),
            host: "10.0.0.99".into(),
            user: Some("root".into()),
            port: Some(22),
            key_path: Some("/keys/provider".into()),
            bastion: Some("provider-bastion.example".into()),
            bastion_user: Some("provider-jump".into()),
            use_kerberos: true,
            console_uri: Some("pve://lab/pve2/qemu/104".into()),
            provider_meta: Some(ProviderMeta {
                provider: Some("proxmox".into()),
                node: Some("pve2".into()),
                node_host: Some("10.0.0.2".into()),
                resource_kind: Some("qemu".into()),
                resource_id: Some("104".into()),
                jump_via_hypervisor: false,
                ..Default::default()
            }),
            ..Default::default()
        }];

        let existing = db.connections_for_source(source.id).unwrap();
        let sync_plan = plan(&incoming, &existing, &HashSet::new(), &source);
        assert_eq!(sync_plan.update.len(), 1);
        apply(&db, &config, &source, sync_plan, None).unwrap();

        let stored = db.connection("vm-104").unwrap().unwrap();
        assert_eq!(stored.host, "10.0.0.50");
        assert_eq!(stored.port, 2222);
        assert_eq!(stored.user, "ops");
        assert_eq!(stored.key_path.as_deref(), Some("/keys/local"));
        assert_eq!(stored.bastion.as_deref(), Some("manual-bastion.example"));
        assert_eq!(stored.bastion_user.as_deref(), Some("manual-jump"));
        assert!(!stored.use_kerberos);
        assert_eq!(
            stored.console_uri.as_deref(),
            Some("pve://lab/pve2/qemu/104")
        );
        let meta = stored.provider_meta.expect("provider_meta updated");
        assert_eq!(meta.node.as_deref(), Some("pve2"));
        assert_eq!(meta.node_host.as_deref(), Some("10.0.0.2"));
        assert!(meta.jump_via_hypervisor);
        assert_eq!(stored.local_overrides.len(), 8);
    }

    #[test]
    fn jump_via_hypervisor_follows_live_migration_and_skips_hypervisor_nodes() {
        let (_dir, db, config) = test_db();
        let source = Source::new(
            "pve-lab".into(),
            SourceKind::Proxmox,
            serde_json::json!({ "jump_via_hypervisor": true }),
        );
        db.add_source(&source).unwrap();

        let initial = vec![
            DiscoveredHost {
                external_id: "node:pve1".into(),
                name: "pve1".into(),
                host: "10.0.0.1".into(),
                user: Some("root".into()),
                provider_meta: Some(ProviderMeta {
                    provider: Some("proxmox".into()),
                    node: Some("pve1".into()),
                    node_host: Some("10.0.0.1".into()),
                    resource_kind: Some("node".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            DiscoveredHost {
                external_id: "qemu:104".into(),
                name: "app-vm".into(),
                host: "192.168.10.104".into(),
                user: Some("ubuntu".into()),
                provider_meta: Some(ProviderMeta {
                    provider: Some("proxmox".into()),
                    node: Some("pve1".into()),
                    node_host: Some("10.0.0.1".into()),
                    resource_kind: Some("qemu".into()),
                    resource_id: Some("104".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
        ];
        let p1 = plan(&initial, &[], &HashSet::new(), &source);
        apply(&db, &config, &source, p1, None).unwrap();

        assert!(db.connection("pve1").unwrap().unwrap().bastion.is_none());
        assert_eq!(
            db.connection("app-vm").unwrap().unwrap().bastion.as_deref(),
            Some("10.0.0.1")
        );

        // Migrate VM from pve1 (10.0.0.1) to pve2 (10.0.0.2).
        let mut migrated = initial;
        migrated[1].provider_meta.as_mut().unwrap().node = Some("pve2".into());
        migrated[1].provider_meta.as_mut().unwrap().node_host = Some("10.0.0.2".into());

        let existing = db.connections_for_source(source.id).unwrap();
        let p2 = plan(&migrated, &existing, &HashSet::new(), &source);
        assert_eq!(p2.update.len(), 1);
        apply(&db, &config, &source, p2, None).unwrap();

        assert_eq!(
            db.connection("app-vm").unwrap().unwrap().bastion.as_deref(),
            Some("10.0.0.2")
        );
    }

    #[test]
    fn proxmox_migrates_legacy_node_scoped_external_id_without_duplicating_or_staling() {
        let (_dir, db, config) = test_db();
        let source = synced_source(SourceKind::Proxmox, &db);

        let mut legacy = Connection::new("web-104".into(), "10.0.1.104".into(), "root".into(), 22);
        legacy.source_id = Some(source.id);
        legacy.external_id = Some("pve-old:qemu:104".into());
        db.add_connection(&legacy).unwrap();

        let incoming = vec![DiscoveredHost {
            external_id: "qemu:104".into(),
            name: "web-104".into(),
            host: "10.0.1.104".into(),
            user: Some("root".into()),
            ..Default::default()
        }];

        let existing = db.connections_for_source(source.id).unwrap();
        let sync_plan = plan(&incoming, &existing, &HashSet::new(), &source);
        assert!(sync_plan.add.is_empty(), "must not duplicate");
        assert!(
            sync_plan.mark_stale.is_empty(),
            "must not mark legacy row stale"
        );
        assert_eq!(sync_plan.update.len(), 1);
        apply(&db, &config, &source, sync_plan, None).unwrap();

        let all = db.connections_for_source(source.id).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, legacy.id);
        assert_eq!(all[0].external_id.as_deref(), Some("qemu:104"));
        assert!(all[0].stale_since.is_none());
    }
}
