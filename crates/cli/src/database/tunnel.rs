use crate::database::Database;
use crate::models::{Tunnel, TunnelKind};
use anyhow::{Context, Result, anyhow};
use chrono::{DateTime, Utc};
use rusqlite::{Row, params};
use uuid::Uuid;

impl Database {
    pub fn add_tunnel(&self, tunnel: &Tunnel) -> Result<()> {
        self.conn.execute(
            "INSERT INTO tunnels (
                id, name, connection_id, kind, bind_host, bind_port,
                remote_host, remote_port, auto_reconnect, description,
                created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                tunnel.id.to_string(),
                tunnel.name,
                tunnel.connection_id.to_string(),
                tunnel.kind.as_str(),
                tunnel.bind_host,
                i64::from(tunnel.bind_port),
                tunnel.remote_host,
                tunnel.remote_port.map(i64::from),
                tunnel.auto_reconnect,
                tunnel.description,
                tunnel.created_at.to_rfc3339(),
                tunnel.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn update_tunnel(&self, tunnel: &Tunnel) -> Result<bool> {
        let rows = self.conn.execute(
            "UPDATE tunnels
             SET name = ?2, connection_id = ?3, kind = ?4, bind_host = ?5, bind_port = ?6,
                 remote_host = ?7, remote_port = ?8, auto_reconnect = ?9, description = ?10,
                 updated_at = ?11
             WHERE id = ?1",
            params![
                tunnel.id.to_string(),
                tunnel.name,
                tunnel.connection_id.to_string(),
                tunnel.kind.as_str(),
                tunnel.bind_host,
                i64::from(tunnel.bind_port),
                tunnel.remote_host,
                tunnel.remote_port.map(i64::from),
                tunnel.auto_reconnect,
                tunnel.description,
                Utc::now().to_rfc3339(),
            ],
        )?;
        Ok(rows > 0)
    }

    pub fn remove_tunnel(&self, name_or_id: &str) -> Result<bool> {
        let rows = self.conn.execute(
            "DELETE FROM tunnels WHERE name = ?1 OR id = ?1",
            params![name_or_id],
        )?;
        Ok(rows > 0)
    }

    pub fn tunnel(&self, name_or_id: &str) -> Result<Option<Tunnel>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, connection_id, kind, bind_host, bind_port,
                    remote_host, remote_port, auto_reconnect, description,
                    created_at, updated_at
             FROM tunnels
             WHERE name = ?1 OR id = ?1",
        )?;
        let mut rows = stmt.query(params![name_or_id])?;
        if let Some(row) = rows.next()? {
            Ok(Some(row_to_tunnel(row)?))
        } else {
            Ok(None)
        }
    }

    pub fn list_tunnels(&self) -> Result<Vec<Tunnel>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, connection_id, kind, bind_host, bind_port,
                    remote_host, remote_port, auto_reconnect, description,
                    created_at, updated_at
             FROM tunnels
             ORDER BY name ASC",
        )?;
        let rows = stmt.query_map([], row_to_tunnel)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn tunnels_for_connection(&self, connection_id: &Uuid) -> Result<Vec<Tunnel>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, connection_id, kind, bind_host, bind_port,
                    remote_host, remote_port, auto_reconnect, description,
                    created_at, updated_at
             FROM tunnels
             WHERE connection_id = ?1
             ORDER BY name ASC",
        )?;
        let rows = stmt.query_map(params![connection_id.to_string()], row_to_tunnel)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }
}

fn row_to_tunnel(row: &Row<'_>) -> rusqlite::Result<Tunnel> {
    let id_str: String = row.get(0)?;
    let conn_id_str: String = row.get(2)?;
    let kind_str: String = row.get(3)?;
    let bind_port_i64: i64 = row.get(5)?;
    let remote_port_opt: Option<i64> = row.get(7)?;
    let created_str: String = row.get(10)?;
    let updated_str: String = row.get(11)?;

    let id = Uuid::parse_str(&id_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let connection_id = Uuid::parse_str(&conn_id_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let kind = TunnelKind::parse(&kind_str).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            3,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unknown tunnel kind '{kind_str}'"),
            )),
        )
    })?;
    let bind_port = u16::try_from(bind_port_i64).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Integer, Box::new(e))
    })?;
    let remote_port = match remote_port_opt {
        Some(p) => Some(u16::try_from(p).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(
                7,
                rusqlite::types::Type::Integer,
                Box::new(e),
            )
        })?),
        None => None,
    };
    let created_at = parse_ts(&created_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(10, rusqlite::types::Type::Text, e.into())
    })?;
    let updated_at = parse_ts(&updated_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(11, rusqlite::types::Type::Text, e.into())
    })?;

    Ok(Tunnel {
        id,
        name: row.get(1)?,
        connection_id,
        kind,
        bind_host: row.get(4)?,
        bind_port,
        remote_host: row.get(6)?,
        remote_port,
        auto_reconnect: row.get(8)?,
        description: row.get(9)?,
        created_at,
        updated_at,
    })
}

fn parse_ts(raw: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .with_context(|| anyhow!("invalid RFC3339 timestamp '{raw}'"))
}
