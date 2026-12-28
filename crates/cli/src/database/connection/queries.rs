use crate::database::Database;
use crate::models::Connection;
use anyhow::{Result, anyhow};
use rusqlite::params;
use std::collections::{HashMap, HashSet};

impl Database {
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
