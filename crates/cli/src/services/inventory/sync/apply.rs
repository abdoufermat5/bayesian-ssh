use super::plan::{compute_updated_connection, effective_jump_via_hypervisor};
use super::{SyncPlan, SyncReport};
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::{Connection, Source, SourceKind};
use crate::services::inventory::config_str;
use anyhow::Result;
use chrono::{Duration, Utc};
use rusqlite::{Transaction, params};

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
