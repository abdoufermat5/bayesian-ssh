mod queries;

use crate::database::{Database, escape_like};
use crate::models::{Session, SessionTextHit};
use anyhow::Result;
use rusqlite::params;
use uuid::Uuid;

impl Database {
    pub fn add_session(&self, session: &Session) -> Result<()> {
        self.conn.execute(
            // `connection_id` is set only when the host is saved: a direct
            // connection is recorded by its target alone.
            "INSERT INTO sessions (id, connection_id, target, started_at, ended_at, status, status_kind, pid, exit_code,
                                   transport, recording_path, cwd, git_root, git_branch, prev_connection_id, local_hour, local_weekday, network_context)
             VALUES (?, (SELECT id FROM connections WHERE id = ?), ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                session.id.to_string(),
                session.connection.id.to_string(),
                session.target(),
                session.started_at.to_rfc3339(),
                session.ended_at.map(|d| d.to_rfc3339()),
                serde_json::to_string(&session.status)?,
                session.status.kind().as_str(),
                session.pid,
                session.exit_code,
                session.transport.as_deref(),
                session.recording_path.as_deref(),
                session.context.cwd.as_deref(),
                session.context.git_root.as_deref(),
                session.context.git_branch.as_deref(),
                session.context.prev_connection_id.map(|id| id.to_string()),
                session.context.local_hour,
                session.context.local_weekday,
                session.context.network_context.as_deref(),
            ],
        )?;
        Ok(())
    }

    pub fn update_session(&self, session: &Session) -> Result<()> {
        self.conn.execute(
            "UPDATE sessions SET
             ended_at = ?, status = ?, status_kind = ?, pid = ?, exit_code = ?, transport = ?,
             recording_path = ?
             WHERE id = ?",
            params![
                session.ended_at.map(|d| d.to_rfc3339()),
                serde_json::to_string(&session.status)?,
                session.status.kind().as_str(),
                session.pid,
                session.exit_code,
                session.transport.as_deref(),
                session.recording_path.as_deref(),
                session.id.to_string(),
            ],
        )?;
        Ok(())
    }

    /// Return the connection ID of the most recent session started at or after `cutoff`.
    pub fn last_connection_since(
        &self,
        cutoff: chrono::DateTime<chrono::Utc>,
    ) -> Result<Option<uuid::Uuid>> {
        use rusqlite::OptionalExtension;
        let mut stmt = self.conn.prepare_cached(
            "SELECT connection_id FROM sessions
             WHERE started_at >= ? AND connection_id IS NOT NULL
             ORDER BY started_at DESC
             LIMIT 1",
        )?;
        let conn_id_str: Option<String> = stmt
            .query_row(params![cutoff.to_rfc3339()], |row| row.get(0))
            .optional()?;
        Ok(conn_id_str.and_then(|s| uuid::Uuid::parse_str(&s).ok()))
    }

    // ──────────────────────────────────────────────────────────────────────────
    // Session history retrieval
    // ──────────────────────────────────────────────────────────────────────────

    pub fn session_history(
        &self,
        connection_filter: Option<&str>,
        limit: usize,
        days: Option<u32>,
        show_failed_only: bool,
    ) -> Result<Vec<crate::models::SessionHistoryEntry>> {
        use crate::models::{SessionHistoryEntry, SessionStatus};
        use chrono::{Duration, Utc};

        let mut query = String::from(
            "SELECT s.id, COALESCE(c.name, s.target, '?'), s.started_at, s.ended_at, s.status, s.exit_code,
                    s.recording_path
             FROM sessions s
             LEFT JOIN connections c ON s.connection_id = c.id
             WHERE 1=1",
        );
        let mut sql_params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();

        if let Some(conn_name) = connection_filter {
            // Escape LIKE wildcards in the user-supplied filter; compare
            // by id (exact) and by name (LIKE) only against the escaped form.
            query.push_str(
                " AND (c.name LIKE ? ESCAPE '\\' OR c.id = ? OR s.target LIKE ? ESCAPE '\\')",
            );
            let escaped = escape_like(conn_name);
            sql_params.push(Box::new(format!("%{}%", escaped)));
            sql_params.push(Box::new(conn_name.to_string()));
            sql_params.push(Box::new(format!("%{}%", escaped)));
        }

        // `checked_sub_signed` instead of `-`: a huge `--days` would push the
        // cutoff out of chrono's range and panic. Such a window covers all
        // history anyway, so it simply means "no cutoff".
        if let Some(cutoff) =
            days.and_then(|d| Utc::now().checked_sub_signed(Duration::days(d.into())))
        {
            query.push_str(" AND s.started_at >= ?");
            sql_params.push(Box::new(cutoff.to_rfc3339()));
        }

        if show_failed_only {
            // Use the structured `status_kind` column so a future
            // `SessionStatus::Error("...")` variant doesn't accidentally
            // match unrelated status names.
            query.push_str(
                " AND (s.status_kind = 'error' OR (s.exit_code IS NOT NULL AND s.exit_code != 0))",
            );
        }

        query.push_str(" ORDER BY s.started_at DESC LIMIT ?");
        sql_params.push(Box::new(limit as i64));

        let mut stmt = self.conn.prepare(&query)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(
            sql_params.iter().map(|p| p.as_ref()),
        ))?;

        let mut entries = Vec::new();
        while let Some(row) = rows.next()? {
            let started_at_str: String = row.get(2)?;
            let ended_at_str: Option<String> = row.get(3)?;
            let status_json: String = row.get(4)?;

            let started_at =
                chrono::DateTime::parse_from_rfc3339(&started_at_str)?.with_timezone(&Utc);
            let ended_at = ended_at_str.and_then(|s| {
                chrono::DateTime::parse_from_rfc3339(&s)
                    .ok()
                    .map(|dt| dt.with_timezone(&Utc))
            });

            let status: SessionStatus = serde_json::from_str(&status_json)
                .unwrap_or(SessionStatus::Error("unknown".to_string()));
            let duration = ended_at.map(|end| end - started_at);

            entries.push(SessionHistoryEntry {
                session_id: row.get(0)?,
                connection_name: row.get(1)?,
                started_at,
                ended_at,
                status,
                exit_code: row.get(5)?,
                duration,
                recording_path: row.get(6)?,
            });
        }
        Ok(entries)
    }

    // ──────────────────────────────────────────────────────────────────────────
    // Session recording FTS5 index & retention
    // ──────────────────────────────────────────────────────────────────────────

    pub fn index_session_text(&self, session_id: Uuid, text: &str) -> Result<()> {
        let id_str = session_id.to_string();
        self.conn.execute(
            "DELETE FROM session_text WHERE session_id = ?",
            params![id_str],
        )?;
        if !text.is_empty() {
            self.conn.execute(
                "INSERT INTO session_text (session_id, content) VALUES (?, ?)",
                params![id_str, text],
            )?;
        }
        Ok(())
    }

    pub fn search_session_text(
        &self,
        query: &str,
        connection_filter: Option<&str>,
        days: Option<u32>,
        limit: usize,
    ) -> Result<Vec<SessionTextHit>> {
        use chrono::{Duration, Utc};

        if query.trim().is_empty() {
            return Ok(Vec::new());
        }

        // Wrap user input as a literal double-quoted phrase so FTS5 syntax
        // (`"`, `*`, `OR`, `NEAR(`, etc.) cannot error or inject operators.
        let fts_phrase = format!("\"{}\"", query.replace('"', "\"\""));

        let mut sql = String::from(
            "SELECT s.id, COALESCE(c.name, s.target, '?'), s.started_at,
                    snippet(session_text, 1, '[', ']', '…', 12)
             FROM session_text
             JOIN sessions s ON s.id = session_text.session_id
             LEFT JOIN connections c ON s.connection_id = c.id
             WHERE session_text MATCH ?",
        );
        let mut sql_params: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(fts_phrase)];

        if let Some(conn_name) = connection_filter {
            sql.push_str(
                " AND (c.name LIKE ? ESCAPE '\\' OR c.id = ? OR s.target LIKE ? ESCAPE '\\')",
            );
            let escaped = escape_like(conn_name);
            sql_params.push(Box::new(format!("%{}%", escaped)));
            sql_params.push(Box::new(conn_name.to_string()));
            sql_params.push(Box::new(format!("%{}%", escaped)));
        }

        if let Some(cutoff) =
            days.and_then(|d| Utc::now().checked_sub_signed(Duration::days(d.into())))
        {
            sql.push_str(" AND s.started_at >= ?");
            sql_params.push(Box::new(cutoff.to_rfc3339()));
        }

        sql.push_str(" ORDER BY s.started_at DESC LIMIT ?");
        sql_params.push(Box::new(limit as i64));

        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(
            sql_params.iter().map(|p| p.as_ref()),
        ))?;

        let mut hits = Vec::new();
        while let Some(row) = rows.next()? {
            let started_at_str: String = row.get(2)?;
            let started_at =
                chrono::DateTime::parse_from_rfc3339(&started_at_str)?.with_timezone(&Utc);
            hits.push(SessionTextHit {
                session_id: row.get(0)?,
                connection_name: row.get(1)?,
                started_at,
                snippet: row.get(3)?,
            });
        }
        Ok(hits)
    }
}

/// Exclusive upper bound for a UTF-8 BINARY prefix range query (`id >= prefix AND id < upper`).
pub(super) fn next_prefix_bound(prefix: &str) -> Option<String> {
    let mut chars: Vec<char> = prefix.chars().collect();
    while let Some(c) = chars.pop() {
        let next_code = if c as u32 == 0xD7FF {
            0xE000
        } else {
            c as u32 + 1
        };
        if let Some(next_char) = char::from_u32(next_code) {
            let mut out: String = chars.into_iter().collect();
            out.push(next_char);
            return Some(out);
        }
    }
    None
}

/// Return the PID if it is a plausible session process that is still alive.
///
/// PIDs come from the database, so guard the `u32 → i32` conversion:
/// 0 would signal our own process group, values above `i32::MAX` wrap to
/// negative (signalling a whole process group), and 1 is init.
pub fn live_pid(pid: u32) -> Option<nix::unistd::Pid> {
    let raw = i32::try_from(pid).ok().filter(|&p| p > 1)?;
    let target = nix::unistd::Pid::from_raw(raw);
    // Signal 0 performs only the existence/permission check.
    nix::sys::signal::kill(target, None).ok().map(|_| target)
}

/// A session row still marked active, as `bssh close` lists it.
#[derive(Debug, Clone)]
pub struct ActiveSession {
    pub id: String,
    /// The connection's name, else the session's target, else `?`.
    pub connection: String,
    pub pid: Option<u32>,
    pub started_at: chrono::DateTime<chrono::Utc>,
}

/// Reads `id, connection, pid, started_at` from a row.
pub(super) fn active_session(row: &rusqlite::Row) -> Result<ActiveSession> {
    let started_str: String = row.get(3)?;
    Ok(ActiveSession {
        id: row.get(0)?,
        connection: row.get(1)?,
        pid: row.get(2)?,
        started_at: chrono::DateTime::parse_from_rfc3339(&started_str)?.with_timezone(&chrono::Utc),
    })
}
