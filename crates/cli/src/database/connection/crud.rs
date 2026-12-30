use super::{BatchInsertResult, UPSERT_CONNECTION_SQL};
use crate::database::Database;
use crate::models::Connection;
use anyhow::{Result, anyhow};
use rusqlite::{OptionalExtension, params};
use std::collections::HashSet;
use tracing::info;

impl Database {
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

    /// Delete multiple connections by ID in a single SQLite transaction,
    /// preserving their session history rows.
    pub fn remove_connections_by_ids(&self, ids: &[uuid::Uuid]) -> Result<usize> {
        if ids.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.unchecked_transaction()?;
        let mut removed = 0usize;
        for id in ids {
            let id_str = id.to_string();
            tx.prepare_cached("UPDATE sessions SET connection_id = NULL WHERE connection_id = ?")?
                .execute(params![&id_str])?;
            tx.prepare_cached("DELETE FROM aliases WHERE connection_id = ?")?
                .execute(params![&id_str])?;
            tx.prepare_cached("DELETE FROM connection_tags WHERE connection_id = ?")?
                .execute(params![&id_str])?;
            removed += tx
                .prepare_cached("DELETE FROM connections WHERE id = ?")?
                .execute(params![&id_str])?;
        }
        tx.commit()?;
        Ok(removed)
    }

    // ──────────────────────────────────────────────────────────────────────────
    // Helper methods
    // ──────────────────────────────────────────────────────────────────────────
}
