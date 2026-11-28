use crate::database::Database;
use crate::models::Workspace;
use anyhow::{Context, Result, anyhow};
use chrono::{DateTime, Utc};
use rusqlite::{Row, params};
use uuid::Uuid;

impl Database {
    pub fn upsert_workspace(&self, workspace: &Workspace) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO workspaces (id, name, description, layout_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(name) DO UPDATE SET
                 description = excluded.description,
                 layout_json = excluded.layout_json,
                 updated_at = ?6",
            params![
                workspace.id.to_string(),
                workspace.name,
                workspace.description,
                workspace.layout_json,
                workspace.created_at.to_rfc3339(),
                now,
            ],
        )?;
        Ok(())
    }

    pub fn remove_workspace(&self, name_or_id: &str) -> Result<bool> {
        let rows = self.conn.execute(
            "DELETE FROM workspaces WHERE name = ?1 OR id = ?1",
            params![name_or_id],
        )?;
        Ok(rows > 0)
    }

    pub fn workspace(&self, name_or_id: &str) -> Result<Option<Workspace>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, description, layout_json, created_at, updated_at
             FROM workspaces
             WHERE name = ?1 OR id = ?1",
        )?;
        let mut rows = stmt.query(params![name_or_id])?;
        if let Some(row) = rows.next()? {
            Ok(Some(row_to_workspace(row)?))
        } else {
            Ok(None)
        }
    }

    pub fn list_workspaces(&self) -> Result<Vec<Workspace>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, description, layout_json, created_at, updated_at
             FROM workspaces
             ORDER BY updated_at DESC, name ASC",
        )?;
        let rows = stmt.query_map([], row_to_workspace)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }
}

fn row_to_workspace(row: &Row<'_>) -> rusqlite::Result<Workspace> {
    let id_str: String = row.get(0)?;
    let created_str: String = row.get(4)?;
    let updated_str: String = row.get(5)?;

    let id = Uuid::parse_str(&id_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let created_at = parse_ts(&created_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, e.into())
    })?;
    let updated_at = parse_ts(&updated_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, e.into())
    })?;

    Ok(Workspace {
        id,
        name: row.get(1)?,
        description: row.get(2)?,
        layout_json: row.get(3)?,
        created_at,
        updated_at,
    })
}

fn parse_ts(raw: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .with_context(|| anyhow!("invalid RFC3339 timestamp '{raw}'"))
}
