use crate::database::Database;
use crate::models::{Snippet, SnippetParam, SnippetRisk};
use anyhow::{Context, Result, anyhow};
use chrono::{DateTime, Utc};
use rusqlite::{Row, params};
use uuid::Uuid;

impl Database {
    pub fn add_snippet(&self, snippet: &Snippet) -> Result<()> {
        let params_json = serde_json::to_string(&snippet.params)?;
        let tags_json = serde_json::to_string(&snippet.tags)?;
        self.conn.execute(
            "INSERT INTO snippets (
                id, name, description, body, params_json, tags_json, risk,
                usage_count, last_used, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                snippet.id.to_string(),
                snippet.name,
                snippet.description,
                snippet.body,
                params_json,
                tags_json,
                snippet.risk.as_str(),
                snippet.usage_count as i64,
                snippet.last_used.map(|t| t.to_rfc3339()),
                snippet.created_at.to_rfc3339(),
                snippet.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn update_snippet(&self, snippet: &Snippet) -> Result<bool> {
        let params_json = serde_json::to_string(&snippet.params)?;
        let tags_json = serde_json::to_string(&snippet.tags)?;
        let rows = self.conn.execute(
            "UPDATE snippets
             SET name = ?2, description = ?3, body = ?4, params_json = ?5,
                 tags_json = ?6, risk = ?7, updated_at = ?8
             WHERE id = ?1",
            params![
                snippet.id.to_string(),
                snippet.name,
                snippet.description,
                snippet.body,
                params_json,
                tags_json,
                snippet.risk.as_str(),
                Utc::now().to_rfc3339(),
            ],
        )?;
        Ok(rows > 0)
    }

    pub fn record_snippet_usage(&self, name_or_id: &str) -> Result<bool> {
        let now = Utc::now().to_rfc3339();
        let rows = self.conn.execute(
            "UPDATE snippets
             SET usage_count = usage_count + 1, last_used = ?2
             WHERE name = ?1 OR id = ?1",
            params![name_or_id, now],
        )?;
        Ok(rows > 0)
    }

    pub fn remove_snippet(&self, name_or_id: &str) -> Result<bool> {
        let rows = self.conn.execute(
            "DELETE FROM snippets WHERE name = ?1 OR id = ?1",
            params![name_or_id],
        )?;
        Ok(rows > 0)
    }

    pub fn snippet(&self, name_or_id: &str) -> Result<Option<Snippet>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, description, body, params_json, tags_json, risk,
                    usage_count, last_used, created_at, updated_at
             FROM snippets
             WHERE name = ?1 OR id = ?1",
        )?;
        let mut rows = stmt.query(params![name_or_id])?;
        if let Some(row) = rows.next()? {
            Ok(Some(row_to_snippet(row)?))
        } else {
            Ok(None)
        }
    }

    pub fn list_snippets(&self) -> Result<Vec<Snippet>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, description, body, params_json, tags_json, risk,
                    usage_count, last_used, created_at, updated_at
             FROM snippets
             ORDER BY usage_count DESC, COALESCE(last_used, created_at) DESC, name ASC",
        )?;
        let rows = stmt.query_map([], row_to_snippet)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }
}

fn row_to_snippet(row: &Row<'_>) -> rusqlite::Result<Snippet> {
    let id_str: String = row.get(0)?;
    let params_raw: String = row.get(4)?;
    let tags_raw: String = row.get(5)?;
    let risk_str: String = row.get(6)?;
    let usage_i64: i64 = row.get(7)?;
    let last_used_opt: Option<String> = row.get(8)?;
    let created_str: String = row.get(9)?;
    let updated_str: String = row.get(10)?;

    let id = Uuid::parse_str(&id_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let params: Vec<SnippetParam> = serde_json::from_str(&params_raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let tags: Vec<String> = serde_json::from_str(&tags_raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let risk = SnippetRisk::parse(&risk_str).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            6,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unknown snippet risk '{risk_str}'"),
            )),
        )
    })?;
    let last_used = match last_used_opt {
        Some(raw) => Some(parse_ts(&raw).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(8, rusqlite::types::Type::Text, e.into())
        })?),
        None => None,
    };
    let created_at = parse_ts(&created_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(9, rusqlite::types::Type::Text, e.into())
    })?;
    let updated_at = parse_ts(&updated_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(10, rusqlite::types::Type::Text, e.into())
    })?;

    Ok(Snippet {
        id,
        name: row.get(1)?,
        description: row.get(2)?,
        body: row.get(3)?,
        params,
        tags,
        risk,
        usage_count: u64::try_from(usage_i64.max(0)).unwrap_or(0),
        last_used,
        created_at,
        updated_at,
    })
}

fn parse_ts(raw: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .with_context(|| anyhow!("invalid RFC3339 timestamp '{raw}'"))
}
