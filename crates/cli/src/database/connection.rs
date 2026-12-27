use crate::database::Database;
use crate::models::Connection;
use anyhow::{Result, anyhow};
use rusqlite::{OptionalExtension, params};
use std::collections::{HashMap, HashSet};
use tracing::info;

/// Summary returned by [`Database::add_connections_batch`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BatchInsertResult {
    pub inserted: usize,
    pub skipped: usize,
    pub errors: Vec<(String, String)>,
}

const UPSERT_CONNECTION_SQL: &str = "INSERT INTO connections
 (id, name, host, user, port, bastion, bastion_user, use_kerberos, key_path, created_at, last_used, tags,
  source_id, external_id, stale_since, forward_agent, pending_change, console_uri, provider_meta, local_overrides)
 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
 ON CONFLICT(id) DO UPDATE SET
    name = excluded.name,
    host = excluded.host,
    user = excluded.user,
    port = excluded.port,
    bastion = excluded.bastion,
    bastion_user = excluded.bastion_user,
    use_kerberos = excluded.use_kerberos,
    key_path = excluded.key_path,
    last_used = excluded.last_used,
    tags = excluded.tags,
    source_id = excluded.source_id,
    external_id = excluded.external_id,
    stale_since = excluded.stale_since,
    forward_agent = excluded.forward_agent,
    pending_change = excluded.pending_change,
    console_uri = excluded.console_uri,
    provider_meta = excluded.provider_meta,
    local_overrides = excluded.local_overrides";

impl Database {
    // ──────────────────────────────────────────────────────────────────────────
    // Connection management
    // ──────────────────────────────────────────────────────────────────────────

    /// Insert or update a connection. Uses an UPSERT keyed on `id` so
    /// importing a backup doesn't accidentally clobber an existing row
    /// that has a different `id` but the same `name`. The tag set is
    /// written transactionally with the connection row.
    pub fn add_connection(&self, connection: &Connection) -> Result<()> {
        connection.validate()?;
        let tx = self.conn.unchecked_transaction()?;
        let conn_id = connection.id.to_string();

        // Detect name conflicts: if a *different* row already owns the
        // name, fail with a typed error rather than silently clobbering.
        let name_clash: Option<String> = {
            let mut stmt =
                tx.prepare_cached("SELECT id FROM connections WHERE name = ? AND id != ?")?;
            stmt.query_row(params![connection.name, conn_id], |row| {
                row.get::<_, String>(0)
            })
            .optional()?
        };
        if let Some(other_id) = name_clash {
            return Err(anyhow!(
                "Duplicate connection name '{}' (existing id: {})",
                connection.name,
                other_id
            ));
        }

        {
            let mut upsert = tx.prepare_cached(UPSERT_CONNECTION_SQL)?;
            upsert.execute(params![
                conn_id,
                connection.name,
                connection.host,
                connection.user,
                connection.port,
                connection.bastion,
                connection.bastion_user,
                connection.use_kerberos,
                connection.key_path,
                connection.created_at.to_rfc3339(),
                connection.last_used.map(|d| d.to_rfc3339()),
                serde_json::to_string(&connection.tags)?,
                connection.source_id.map(|id| id.to_string()),
                connection.external_id,
                connection.stale_since.map(|d| d.to_rfc3339()),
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
            ])?;

            // Replace tag set atomically within the same transaction.
            let mut del_tags =
                tx.prepare_cached("DELETE FROM connection_tags WHERE connection_id = ?")?;
            del_tags.execute(params![conn_id])?;
            let mut ins_tag = tx.prepare_cached(
                "INSERT OR IGNORE INTO connection_tags (connection_id, tag) VALUES (?, ?)",
            )?;
            for tag in &connection.tags {
                if let Some(normalized) = Connection::normalize_tag(tag) {
                    ins_tag.execute(params![conn_id, normalized])?;
                }
            }
        }

        tx.commit()?;
        info!("Connection '{}' added to database", connection.name);
        Ok(())
    }

    /// Insert a batch of connections inside a single SQLite transaction.
    ///
    /// Existing names (either already in the database or earlier in `connections`)
    /// are skipped rather than overwriting. Connections that fail validation are
    /// recorded in [`BatchInsertResult::errors`] without aborting the rest.
    pub fn add_connections_batch(&self, connections: &[Connection]) -> Result<BatchInsertResult> {
        let mut result = BatchInsertResult::default();
        if connections.is_empty() {
            return Ok(result);
        }

        let tx = self.conn.unchecked_transaction()?;
        let mut existing_names: HashSet<String> = {
            let mut stmt = tx.prepare_cached("SELECT name FROM connections")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };

        {
            let mut upsert = tx.prepare_cached(UPSERT_CONNECTION_SQL)?;
            let mut del_tags =
                tx.prepare_cached("DELETE FROM connection_tags WHERE connection_id = ?")?;
            let mut ins_tag = tx.prepare_cached(
                "INSERT OR IGNORE INTO connection_tags (connection_id, tag) VALUES (?, ?)",
            )?;

            for connection in connections {
                if existing_names.contains(&connection.name) {
                    result.skipped += 1;
                    continue;
                }
                if let Err(e) = connection.validate() {
                    result.errors.push((connection.name.clone(), e.to_string()));
                    continue;
                }

                let conn_id = connection.id.to_string();
                let tags_json = serde_json::to_string(&connection.tags)?;
                let pending_json = connection
                    .pending_change
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()?;
                let provider_meta_json = connection
                    .provider_meta
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()?;
                let local_overrides_json = serde_json::to_string(&connection.local_overrides)?;

                upsert.execute(params![
                    conn_id,
                    connection.name,
                    connection.host,
                    connection.user,
                    connection.port,
                    connection.bastion,
                    connection.bastion_user,
                    connection.use_kerberos,
                    connection.key_path,
                    connection.created_at.to_rfc3339(),
                    connection.last_used.map(|d| d.to_rfc3339()),
                    tags_json,
                    connection.source_id.map(|id| id.to_string()),
                    connection.external_id,
                    connection.stale_since.map(|d| d.to_rfc3339()),
                    connection.forward_agent,
                    pending_json,
                    connection.console_uri,
                    provider_meta_json,
                    local_overrides_json,
                ])?;
                del_tags.execute(params![conn_id])?;
                for tag in &connection.tags {
                    if let Some(normalized) = Connection::normalize_tag(tag) {
                        ins_tag.execute(params![conn_id, normalized])?;
                    }
                }

                existing_names.insert(connection.name.clone());
                result.inserted += 1;
            }
        }

        tx.commit()?;
        Ok(result)
    }

    /// Return names of connections that do not belong to `source_id`.
    pub fn connection_names_not_in_source(&self, source_id: uuid::Uuid) -> Result<HashSet<String>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT name FROM connections WHERE source_id IS NULL OR source_id != ?1",
        )?;
        let rows = stmt.query_map(params![source_id.to_string()], |row| {
            row.get::<_, String>(0)
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Hydrate full `Connection` rows (without tags/aliases) for the given IDs,
    /// preserving the input ID order.
    pub(crate) fn connections_by_ids(&self, ids: &[String]) -> Result<Vec<Connection>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut by_id: HashMap<String, Connection> = HashMap::with_capacity(ids.len());
        for chunk in ids.chunks(500) {
            let placeholders = vec!["?"; chunk.len()].join(",");
            let sql = format!(
                "SELECT id, name, host, user, port, bastion, bastion_user, use_kerberos, key_path,
                        created_at, last_used, source_id, external_id, stale_since, forward_agent,
                        pending_change, console_uri, provider_meta, local_overrides
                 FROM connections
                 WHERE id IN ({placeholders})"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let sql_params: Vec<&dyn rusqlite::ToSql> =
                chunk.iter().map(|id| id as &dyn rusqlite::ToSql).collect();
            let mut rows = stmt.query(rusqlite::params_from_iter(sql_params.iter()))?;
            while let Some(row) = rows.next()? {
                let conn = self.row_to_connection(row)?;
                by_id.insert(conn.id.to_string(), conn);
            }
        }
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(conn) = by_id.remove(id) {
                out.push(conn);
            }
        }
        Ok(out)
    }

    pub fn connection(&self, name_or_id: &str) -> Result<Option<Connection>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, name, host, user, port, bastion, bastion_user, use_kerberos, key_path, created_at, last_used, source_id, external_id, stale_since, forward_agent, pending_change, console_uri, provider_meta, local_overrides
             FROM connections
             WHERE id = ? OR name = ?",
        )?;

        let mut rows = stmt.query(params![name_or_id, name_or_id])?;

        if let Some(row) = rows.next()? {
            let mut connection = self.row_to_connection(row)?;
            // `connection_tags` is authoritative. Never fall back to the
            // legacy JSON column: it is stale once tags have been removed.
            connection.tags = self.tags_for_connection(&connection.id.to_string())?;
            Ok(Some(connection))
        } else {
            Ok(None)
        }
    }

    pub fn list_connections(
        &self,
        tag_filter: Option<&str>,
        recent_only: bool,
    ) -> Result<Vec<Connection>> {
        let mut query = String::from(
            "SELECT id, name, host, user, port, bastion, bastion_user, use_kerberos, key_path, created_at, last_used, source_id, external_id, stale_since, forward_agent, pending_change, console_uri, provider_meta, local_overrides
             FROM connections",
        );

        let mut conditions = Vec::new();
        let mut sql_params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();

        if let Some(tag) = tag_filter {
            // Exact-match against the normalized tags table; no JSON LIKE.
            conditions.push("id IN (SELECT connection_id FROM connection_tags WHERE tag = ?)");
            sql_params.push(Box::new(
                Connection::normalize_tag(tag).ok_or_else(|| anyhow!("invalid tag filter"))?,
            ));
        }

        if recent_only {
            conditions.push("last_used IS NOT NULL");
        }

        if !conditions.is_empty() {
            query.push_str(" WHERE ");
            query.push_str(&conditions.join(" AND "));
        }

        query.push_str(" ORDER BY last_used DESC NULLS LAST, name ASC");

        let mut stmt = self.conn.prepare(&query)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(
            sql_params.iter().map(|p| p.as_ref()),
        ))?;

        let mut connections = Vec::new();
        let mut ids = Vec::new();
        while let Some(row) = rows.next()? {
            let conn = self.row_to_connection(row)?;
            ids.push(conn.id.to_string());
            connections.push(conn);
        }

        // Batch-fetch tags in a single query (avoids N+1).
        let tag_map = self.tags_for_connections(&ids)?;
        for conn in &mut connections {
            if let Some(tags) = tag_map.get(&conn.id.to_string()) {
                conn.tags = tags.clone();
            }
        }

        // Batch-fetch aliases in a single query as well.
        let alias_map = self.aliases_for_connections(&ids)?;
        for conn in &mut connections {
            if let Some(aliases) = alias_map.get(&conn.id.to_string()) {
                conn.aliases = aliases.clone();
            }
        }

        Ok(connections)
    }

    pub fn update_connection(&self, connection: &Connection) -> Result<()> {
        connection.validate()?;
        let tx = self.conn.unchecked_transaction()?;

        // Don't allow renaming onto an existing name.
        let clash: Option<String> = tx
            .query_row(
                "SELECT id FROM connections WHERE name = ? AND id != ?",
                params![connection.name, connection.id.to_string()],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        if let Some(other_id) = clash {
            return Err(anyhow!(
                "Cannot rename: name '{}' is already used by connection {}",
                connection.name,
                other_id
            ));
        }

        let rows = tx.execute(
            "UPDATE connections SET
             name = ?, host = ?, user = ?, port = ?, bastion = ?, bastion_user = ?,
             use_kerberos = ?, key_path = ?, last_used = ?, tags = ?,
             source_id = ?, external_id = ?, stale_since = ?,
             forward_agent = ?, pending_change = ?,
             console_uri = ?, provider_meta = ?, local_overrides = ?
             WHERE id = ?",
            params![
                connection.name,
                connection.host,
                connection.user,
                connection.port,
                connection.bastion,
                connection.bastion_user,
                connection.use_kerberos,
                connection.key_path,
                connection.last_used.map(|d| d.to_rfc3339()),
                serde_json::to_string(&connection.tags)?,
                connection.source_id.map(|id| id.to_string()),
                connection.external_id,
                connection.stale_since.map(|d| d.to_rfc3339()),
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
                connection.id.to_string(),
            ],
        )?;
        if rows == 0 {
            return Err(anyhow!(
                "Connection '{}' was not found or could not be updated",
                connection.name
            ));
        }

        // Re-sync the tag set inside the same transaction.
        {
            let conn_id = connection.id.to_string();
            let mut del =
                tx.prepare_cached("DELETE FROM connection_tags WHERE connection_id = ?")?;
            del.execute(params![conn_id])?;
            let mut ins = tx.prepare_cached(
                "INSERT OR IGNORE INTO connection_tags (connection_id, tag) VALUES (?, ?)",
            )?;
            for tag in &connection.tags {
                if let Some(normalized) = Connection::normalize_tag(tag) {
                    ins.execute(params![conn_id, normalized])?;
                }
            }
        }
        tx.commit()?;

        info!("Connection '{}' updated in database", connection.name);
        Ok(())
    }

    /// Best-effort "touch" of a connection's `last_used` timestamp.
    ///
    /// Unlike [`Database::update_connection`] this does NOT error when the
    /// row has been concurrently deleted (which would otherwise fail a
    /// connect that raced with a `bssh remove`). This is the correct
    /// semantics for the connect path, where updating recency is a nice
    /// to have but not a hard requirement.
    pub fn touch_connection(&self, connection: &Connection) -> Result<()> {
        let mut stmt = self
            .conn
            .prepare_cached("UPDATE connections SET last_used = ? WHERE id = ?")?;
        stmt.execute(params![
            connection.last_used.map(|d| d.to_rfc3339()),
            connection.id.to_string()
        ])?;
        Ok(())
    }

    /// Accept the route changes a team sync made to `id`: clear the pending
    /// record so the next connect proceeds normally.
    pub fn clear_pending_change(&self, id: &uuid::Uuid) -> Result<()> {
        self.conn.execute(
            "UPDATE connections SET pending_change = NULL WHERE id = ?",
            params![id.to_string()],
        )?;
        Ok(())
    }

    /// Set `bastion` and `bastion_user` on a batch of connections in a single
    /// transaction, marking both fields in `local_overrides` so non-Team syncs
    /// preserve the override.
    pub fn bulk_set_bastion(
        &self,
        ids: &[uuid::Uuid],
        bastion: Option<&str>,
        bastion_user: Option<&str>,
    ) -> Result<usize> {
        if let Some(b) = bastion {
            crate::models::validation::validate_bastion_field(b)?;
        }
        if let Some(bu) = bastion_user {
            crate::models::validation::validate_user_field(bu, "Bastion user")?;
        }
        if ids.is_empty() {
            return Ok(0);
        }

        let tx = self.conn.unchecked_transaction()?;
        let mut updated = 0usize;
        {
            let mut sel =
                tx.prepare_cached("SELECT local_overrides FROM connections WHERE id = ?")?;
            let mut upd = tx.prepare_cached(
                "UPDATE connections
                 SET bastion = ?1, bastion_user = ?2, local_overrides = ?3
                 WHERE id = ?4",
            )?;
            for id in ids {
                let id_str = id.to_string();
                let current: Option<String> = sel
                    .query_row(params![id_str], |row| row.get(0))
                    .optional()?;
                let Some(overrides_json) = current else {
                    continue;
                };
                let mut overrides: Vec<String> = serde_json::from_str(&overrides_json)
                    .unwrap_or_else(|e| {
                        tracing::warn!("unparseable local_overrides JSON for {id_str}: {e}");
                        Vec::new()
                    });
                for field in ["bastion", "bastion_user"] {
                    if !overrides.iter().any(|f| f == field) {
                        overrides.push(field.to_string());
                    }
                }
                overrides.sort();
                overrides.dedup();
                let new_overrides = serde_json::to_string(&overrides)?;
                updated += upd.execute(params![bastion, bastion_user, new_overrides, id_str])?;
            }
        }
        tx.commit()?;
        Ok(updated)
    }

    /// Clear all `local_overrides` flags for a connection so subsequent syncs
    /// resume managing its fields.
    pub fn reset_connection_overrides(&self, id: uuid::Uuid) -> Result<bool> {
        let rows = self.conn.execute(
            "UPDATE connections SET local_overrides = '[]' WHERE id = ?",
            params![id.to_string()],
        )?;
        Ok(rows > 0)
    }

    pub fn remove_connection(&self, name_or_id: &str) -> Result<bool> {
        let connection_id = if let Some(conn) = self.connection(name_or_id)? {
            conn.id.to_string()
        } else {
            return Ok(false);
        };

        // One transaction so a crash mid-way can't leave orphan rows. The
        // host's sessions stay in the history under their target: removing
        // a host must not erase the record of who connected to it.
        let tx = self.conn.unchecked_transaction()?;
        let sessions_kept = tx.execute(
            "UPDATE sessions SET connection_id = NULL WHERE connection_id = ?",
            params![connection_id],
        )?;
        tx.execute(
            "DELETE FROM aliases WHERE connection_id = ?",
            params![connection_id],
        )?;
        tx.execute(
            "DELETE FROM connection_tags WHERE connection_id = ?",
            params![connection_id],
        )?;
        let rows_affected = tx.execute(
            "DELETE FROM connections WHERE id = ?",
            params![connection_id],
        )?;
        tx.commit()?;

        info!(
            "Deleted connection '{}', kept its {} sessions in the history",
            name_or_id, sessions_kept
        );
        Ok(rows_affected > 0)
    }

    // ──────────────────────────────────────────────────────────────────────────
    // Helper methods
    // ──────────────────────────────────────────────────────────────────────────

    /// Convert a single row into a `Connection`. Tags are NOT read here;
    /// callers should fetch them from `connection_tags` (in a single batch
    /// query where possible, see [`Database::tags_for_connections`]).
    pub(crate) fn row_to_connection(&self, row: &rusqlite::Row) -> Result<Connection> {
        let id_str: String = row.get(0)?;
        let id = uuid::Uuid::parse_str(&id_str)?;

        Ok(Connection {
            id,
            name: row.get(1)?,
            host: row.get(2)?,
            user: row.get(3)?,
            port: row.get(4)?,
            bastion: row.get(5)?,
            bastion_user: row.get(6)?,
            use_kerberos: row.get(7)?,
            key_path: row.get(8)?,
            aliases: Vec::new(), // Loaded separately when needed
            created_at: chrono::DateTime::parse_from_rfc3339(&row.get::<_, String>(9)?)?
                .with_timezone(&chrono::Utc),
            last_used: row.get::<_, Option<String>>(10)?.and_then(|s| {
                chrono::DateTime::parse_from_rfc3339(&s)
                    .ok()
                    .map(|dt| dt.with_timezone(&chrono::Utc))
            }),
            tags: Vec::new(),
            source_id: row
                .get::<_, Option<String>>(11)?
                .and_then(|s| uuid::Uuid::parse_str(&s).ok()),
            external_id: row.get(12)?,
            stale_since: row.get::<_, Option<String>>(13)?.and_then(|s| {
                chrono::DateTime::parse_from_rfc3339(&s)
                    .ok()
                    .map(|dt| dt.with_timezone(&chrono::Utc))
            }),
            forward_agent: row.get(14)?,
            // A row written by a newer build with an unknown shape must not
            // take the whole connection list down, AND must fail closed as
            // unconfirmed so the route-change gate cannot be bypassed.
            pending_change: row.get::<_, Option<String>>(15)?.map(|s| {
                serde_json::from_str(&s).unwrap_or_else(|e| {
                    tracing::warn!("unparseable pending_change JSON (failing closed): {e}");
                    crate::models::PendingChange::unknown_shape()
                })
            }),
            console_uri: row.get(16)?,
            provider_meta: row.get::<_, Option<String>>(17)?.and_then(|s| {
                serde_json::from_str(&s)
                    .map_err(|e| tracing::warn!("unparseable provider_meta JSON: {e}"))
                    .ok()
            }),
            local_overrides: row
                .get::<_, Option<String>>(18)?
                .map(|s| {
                    serde_json::from_str(&s).unwrap_or_else(|e| {
                        tracing::warn!("unparseable local_overrides JSON: {e}");
                        Vec::new()
                    })
                })
                .unwrap_or_default(),
        })
    }

    pub fn stats(&self) -> Result<crate::models::ConnectionStats> {
        let total_connections: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM connections", [], |row| row.get(0))?;

        // Helper to map any anyhow error from `row_to_connection` to a
        // generic SQL conversion error (rusqlite's closures must
        // return `Result<_, rusqlite::Error>`).
        let map_err_rusqlite = |e: anyhow::Error| -> rusqlite::Error {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                Box::new(std::io::Error::other(e.to_string())),
            )
        };

        // Single query for most-recently-used.
        let most_used = self
            .conn
            .query_row(
                "SELECT id, name, host, user, port, bastion, bastion_user, use_kerberos, key_path, created_at, last_used, source_id, external_id, stale_since, forward_agent, pending_change, console_uri, provider_meta, local_overrides
                 FROM connections
                 WHERE last_used IS NOT NULL
                 ORDER BY last_used DESC
                 LIMIT 1",
                [],
                |row| self.row_to_connection(row).map_err(map_err_rusqlite),
            )
            .ok();

        // Single query for the ten most-recently-used.
        let mut recent_stmt = self.conn.prepare_cached(
            "SELECT id, name, host, user, port, bastion, bastion_user, use_kerberos, key_path, created_at, last_used, source_id, external_id, stale_since, forward_agent, pending_change, console_uri, provider_meta, local_overrides
             FROM connections
             WHERE last_used IS NOT NULL
             ORDER BY last_used DESC
             LIMIT 10",
        )?;
        let recent_rows = recent_stmt.query_map([], |row| {
            self.row_to_connection(row).map_err(map_err_rusqlite)
        })?;
        let mut recent_connections: Vec<Connection> = recent_rows.filter_map(Result::ok).collect();

        // Batch-fetch tags for all "stats" connections in one query.
        let mut all_ids: Vec<String> = recent_connections
            .iter()
            .map(|c| c.id.to_string())
            .collect();
        if let Some(ref m) = most_used {
            let id = m.id.to_string();
            if !all_ids.contains(&id) {
                all_ids.push(id);
            }
        }
        let tag_map = self.tags_for_connections(&all_ids)?;
        for conn in &mut recent_connections {
            if let Some(tags) = tag_map.get(&conn.id.to_string()) {
                conn.tags = tags.clone();
            }
        }

        // Tag counts from a single GROUP BY (no full table scan in Rust).
        let tag_counts = self.tag_counts()?;

        let most_used = most_used.map(|mut c| {
            if let Some(tags) = tag_map.get(&c.id.to_string()) {
                c.tags = tags.clone();
            }
            c
        });

        Ok(crate::models::ConnectionStats {
            total_connections: total_connections as usize,
            most_used,
            recently_used: recent_connections,
            by_tag: tag_counts,
        })
    }
}
