use super::{ActiveSession, active_session, live_pid, next_prefix_bound};
use crate::database::{Database, escape_like};
use crate::models::SessionStatusKind;
use anyhow::Result;
use rusqlite::params;
use uuid::Uuid;

impl Database {
    pub fn recording_path(&self, session_id_or_prefix: &str) -> Result<Option<(Uuid, String)>> {
        use rusqlite::OptionalExtension;

        let trimmed = session_id_or_prefix.trim();
        // Exact UUID: point lookup on the PRIMARY KEY B-tree.
        if let Ok(uuid) = Uuid::parse_str(trimmed) {
            let mut stmt = self
                .conn
                .prepare_cached("SELECT recording_path FROM sessions WHERE id = ?1")?;
            let rec_path: Option<Option<String>> = stmt
                .query_row(params![uuid.to_string()], |row| row.get(0))
                .optional()?;
            return Ok(rec_path
                .flatten()
                .filter(|p| !p.is_empty())
                .map(|path| (uuid, path)));
        }

        if trimmed.len() < 6 {
            anyhow::bail!(
                "session ID prefix '{}' is too short (use at least 6 characters)",
                trimmed
            );
        }
        let normalized = trimmed.to_lowercase();

        // BINARY range query uses the PRIMARY KEY B-tree instead of scanning
        // every row (SQLite's LIKE is case-insensitive and cannot use a BINARY PK).
        let matches: Vec<(String, Option<String>)> =
            if let Some(upper) = next_prefix_bound(&normalized) {
                let mut stmt = self.conn.prepare_cached(
                    "SELECT id, recording_path
                     FROM sessions
                     WHERE id >= ?1 AND id < ?2
                     ORDER BY started_at DESC",
                )?;
                let rows = stmt.query_map(params![normalized, upper], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
                })?;
                rows.collect::<rusqlite::Result<_>>()?
            } else {
                let mut stmt = self.conn.prepare_cached(
                    "SELECT id, recording_path
                     FROM sessions
                     WHERE id >= ?1
                     ORDER BY started_at DESC",
                )?;
                let rows = stmt.query_map(params![normalized], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
                })?;
                rows.collect::<rusqlite::Result<_>>()?
            };

        let mut iter = matches.into_iter();
        match (iter.next(), iter.next()) {
            (None, _) => Ok(None),
            (Some((id_str, rec_path)), None) => match rec_path.filter(|p| !p.is_empty()) {
                Some(path) => Ok(Some((Uuid::parse_str(&id_str)?, path))),
                None => Ok(None),
            },
            (Some(first), Some(second)) => {
                let ids: Vec<String> = [first, second]
                    .into_iter()
                    .chain(iter)
                    .map(|(id, _)| id)
                    .collect();
                anyhow::bail!(
                    "ambiguous session ID prefix '{}'; matches: {}",
                    trimmed,
                    ids.join(", ")
                );
            }
        }
    }

    pub fn prune_recordings(&self, older_than_days: u32) -> Result<Vec<String>> {
        use chrono::{Duration, Utc};

        if older_than_days == 0 {
            return Ok(Vec::new());
        }
        let Some(cutoff) = Utc::now().checked_sub_signed(Duration::days(older_than_days.into()))
        else {
            return Ok(Vec::new());
        };
        let cutoff_str = cutoff.to_rfc3339();

        let expired: Vec<(String, String)> = {
            let mut stmt = self.conn.prepare(
                "SELECT id, recording_path
                 FROM sessions
                 WHERE recording_path IS NOT NULL AND started_at < ?",
            )?;
            let rows = stmt.query_map(params![cutoff_str], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            rows.collect::<rusqlite::Result<_>>()?
        };

        if expired.is_empty() {
            return Ok(Vec::new());
        }

        let tx = self.conn.unchecked_transaction()?;
        let mut paths = Vec::with_capacity(expired.len());
        for (id, path) in expired {
            tx.execute("DELETE FROM session_text WHERE session_id = ?", params![id])?;
            tx.execute(
                "UPDATE sessions SET recording_path = NULL WHERE id = ?",
                params![id],
            )?;
            paths.push(path);
        }
        tx.commit()?;
        Ok(paths)
    }

    // ──────────────────────────────────────────────────────────────────────────
    // Active session management
    // ──────────────────────────────────────────────────────────────────────────

    /// Sessions still marked active, newest first.
    pub fn active_sessions(&self) -> Result<Vec<ActiveSession>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT s.id, COALESCE(c.name, s.target, '?'), s.pid, s.started_at
             FROM sessions s
             LEFT JOIN connections c ON s.connection_id = c.id
             WHERE s.ended_at IS NULL AND s.status_kind = 'active'
             ORDER BY s.started_at DESC",
        )?;
        let mut rows = stmt.query([])?;
        let mut sessions = Vec::new();
        while let Some(row) = rows.next()? {
            sessions.push(active_session(row)?);
        }
        Ok(sessions)
    }

    /// Active sessions whose connection name, id or target matches `target`.
    pub fn active_sessions_for_connection(&self, target: &str) -> Result<Vec<ActiveSession>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT s.id, COALESCE(c.name, s.target, '?'), s.pid, s.started_at
             FROM sessions s
             LEFT JOIN connections c ON s.connection_id = c.id
             WHERE s.ended_at IS NULL AND s.status_kind = 'active'
               AND (c.name LIKE ?1 ESCAPE '\\' OR c.id = ?2 OR s.target LIKE ?1 ESCAPE '\\')
             ORDER BY s.started_at DESC",
        )?;
        let escaped = escape_like(target);
        let like_pattern = format!("%{}%", escaped);
        let mut rows = stmt.query(params![like_pattern, target])?;
        let mut sessions = Vec::new();
        while let Some(row) = rows.next()? {
            sessions.push(active_session(row)?);
        }
        Ok(sessions)
    }

    pub fn mark_session_terminated(&self, session_id: &str, exit_code: i32) -> Result<()> {
        let mut stmt = self.conn.prepare_cached(
            "UPDATE sessions SET ended_at = ?, status = ?, status_kind = ?, exit_code = ? WHERE id = ?",
        )?;
        stmt.execute(params![
            chrono::Utc::now().to_rfc3339(),
            serde_json::to_string(&crate::models::SessionStatus::Terminated)?,
            SessionStatusKind::Terminated.as_str(),
            exit_code,
            session_id
        ])?;
        Ok(())
    }

    pub fn mark_all_sessions_terminated(&self) -> Result<()> {
        self.conn.execute(
            "UPDATE sessions
             SET ended_at = ?, status = ?, status_kind = ?, exit_code = -1
             WHERE ended_at IS NULL",
            params![
                chrono::Utc::now().to_rfc3339(),
                serde_json::to_string(&crate::models::SessionStatus::Terminated)?,
                SessionStatusKind::Terminated.as_str(),
            ],
        )?;
        Ok(())
    }

    /// Close sessions still recorded as open whose process is gone: the app
    /// or terminal was killed, crashed, or quit before the exit was written.
    /// The exit code is unknown, so it is left NULL. Returns the connection
    /// name and PID of every session closed.
    pub fn close_stale_sessions(&self) -> Result<Vec<(String, Option<u32>)>> {
        let open: Vec<(String, String, Option<u32>)> = {
            let mut stmt = self.conn.prepare(
                "SELECT s.id, COALESCE(c.name, s.target, '?'), s.pid
                 FROM sessions s
                 LEFT JOIN connections c ON s.connection_id = c.id
                 WHERE s.ended_at IS NULL",
            )?;
            let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };

        let stale: Vec<(String, String, Option<u32>)> = open
            .into_iter()
            .filter(|(_, _, pid)| pid.and_then(live_pid).is_none())
            .collect();
        if stale.is_empty() {
            return Ok(Vec::new());
        }

        let ended_at = chrono::Utc::now().to_rfc3339();
        let status_json = serde_json::to_string(&crate::models::SessionStatus::Terminated)?;
        let status_kind = SessionStatusKind::Terminated.as_str();

        let tx = self.conn.unchecked_transaction()?;
        let mut closed = Vec::with_capacity(stale.len());
        {
            let mut stmt = tx.prepare_cached(
                "UPDATE sessions SET ended_at = ?, status = ?, status_kind = ?
                 WHERE id = ? AND ended_at IS NULL",
            )?;
            for (id, name, pid) in stale {
                stmt.execute(params![ended_at, status_json, status_kind, id])?;
                closed.push((name, pid));
            }
        }
        tx.commit()?;
        Ok(closed)
    }
}
