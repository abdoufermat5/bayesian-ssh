use super::{OutboxRow, TeamsStore, parse_time, to_i64};
use anyhow::{Result, anyhow};
use bssh_teams_proto::api::EncryptedEntry;
use chrono::Utc;
use rusqlite::{OptionalExtension, params};
use uuid::Uuid;

impl TeamsStore {
    /// Apply pulled entries and advance the pull cursor, atomically. Per
    /// `entry_id` the highest revision wins. `cursor` is the highest revision
    /// the page covered, including entries the caller rejected. Returns how many entries changed
    /// the local copy.
    pub fn apply_pulled(
        &self,
        team_id: Uuid,
        entries: &[EncryptedEntry],
        cursor: u64,
    ) -> Result<usize> {
        let mut sorted: Vec<&EncryptedEntry> = entries.iter().collect();
        sorted.sort_by_key(|e| e.revision);
        let tx = self.db.conn.unchecked_transaction()?;
        let mut applied = 0;
        let mut max_rev = cursor;
        for e in sorted {
            applied += upsert_entry(&tx, team_id, e)?;
            max_rev = max_rev.max(e.revision);
        }
        tx.execute(
            "UPDATE teams_local SET last_pulled_revision = MAX(last_pulled_revision, ?2)
             WHERE team_id = ?1",
            params![team_id.to_string(), to_i64(max_rev)?],
        )?;
        tx.commit()?;
        Ok(applied)
    }

    /// Record an entry the server accepted, so local reads see its revision
    /// before the next pull.
    pub fn record_accepted(
        &self,
        team_id: Uuid,
        entry: &EncryptedEntry,
        revision: u64,
    ) -> Result<()> {
        let mut e = entry.clone();
        e.revision = revision;
        upsert_entry(&self.db.conn, team_id, &e)?;
        Ok(())
    }

    pub fn entry(&self, team_id: Uuid, entry_id: Uuid) -> Result<Option<EncryptedEntry>> {
        let json: Option<String> = self
            .db
            .conn
            .query_row(
                "SELECT entry_json FROM vault_entries WHERE team_id = ?1 AND entry_id = ?2",
                params![team_id.to_string(), entry_id.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        json.map(|j| serde_json::from_str(&j).map_err(Into::into))
            .transpose()
    }

    /// Load the latest stored entries for `entry_ids` in one query per chunk.
    pub fn entries_by_ids(
        &self,
        team_id: Uuid,
        entry_ids: &[Uuid],
    ) -> Result<std::collections::HashMap<Uuid, EncryptedEntry>> {
        let mut found = std::collections::HashMap::new();
        if entry_ids.is_empty() {
            return Ok(found);
        }
        const CHUNK: usize = 400;
        let team = team_id.to_string();
        for chunk in entry_ids.chunks(CHUNK) {
            let placeholders = (0..chunk.len())
                .map(|i| format!("?{}", i + 2))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT entry_id, entry_json FROM vault_entries WHERE team_id = ?1 AND entry_id IN ({placeholders})"
            );
            let mut stmt = self.db.conn.prepare(&sql)?;
            let mut params: Vec<String> = Vec::with_capacity(chunk.len() + 1);
            params.push(team.clone());
            params.extend(chunk.iter().map(Uuid::to_string));
            let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
            while let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                let json: String = row.get(1)?;
                let entry_id = Uuid::parse_str(&id)
                    .map_err(|e| anyhow!("invalid stored entry id '{id}': {e}"))?;
                found.insert(entry_id, serde_json::from_str(&json)?);
            }
        }
        Ok(found)
    }

    /// Latest encrypted entry per `entry_id`, in revision order.
    pub fn entries(&self, team_id: Uuid) -> Result<Vec<EncryptedEntry>> {
        let mut stmt = self
            .db
            .conn
            .prepare("SELECT entry_json FROM vault_entries WHERE team_id = ?1 ORDER BY revision")?;
        let rows = stmt.query_map([team_id.to_string()], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(serde_json::from_str(&row?)?);
        }
        Ok(out)
    }

    // -- outbox --------------------------------------------------------------

    /// Queue a sealed edit. A newer edit to the same entry replaces the older one.
    pub fn queue_outbox(&self, team_id: Uuid, entry: &EncryptedEntry) -> Result<()> {
        self.db.conn.execute(
            "INSERT OR REPLACE INTO vault_outbox
                 (team_id, entry_id, base_revision, sealed_entry_json, queued_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                team_id.to_string(),
                entry.entry_id.to_string(),
                to_i64(entry.base_revision)?,
                serde_json::to_string(entry)?,
                Utc::now().to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    /// Pending edits, oldest first.
    pub fn outbox(&self, team_id: Uuid) -> Result<Vec<OutboxRow>> {
        let mut stmt = self.db.conn.prepare(
            "SELECT sealed_entry_json, queued_at FROM vault_outbox
             WHERE team_id = ?1 ORDER BY queued_at, rowid",
        )?;
        let rows = stmt.query_map([team_id.to_string()], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (json, queued) = row?;
            out.push(OutboxRow {
                entry: serde_json::from_str(&json)?,
                sealed_json: json,
                queued_at: parse_time(&queued)?,
            });
        }
        Ok(out)
    }

    /// Remove an outbox row, but only if it still holds exactly `sealed_json`
    /// (a newer edit queued meanwhile stays). Returns whether a row was removed.
    pub fn remove_outbox_exact(
        &self,
        team_id: Uuid,
        entry_id: Uuid,
        sealed_json: &str,
    ) -> Result<bool> {
        let n = self.db.conn.execute(
            "DELETE FROM vault_outbox
             WHERE team_id = ?1 AND entry_id = ?2 AND sealed_entry_json = ?3",
            params![team_id.to_string(), entry_id.to_string(), sealed_json],
        )?;
        Ok(n > 0)
    }

    /// Replace a pending edit with a re-sealed one, only if `old_json` is
    /// still what is queued.
    pub fn replace_outbox_exact(
        &self,
        team_id: Uuid,
        old_json: &str,
        new_entry: &EncryptedEntry,
    ) -> Result<bool> {
        let n = self.db.conn.execute(
            "UPDATE vault_outbox SET base_revision = ?4, sealed_entry_json = ?5
             WHERE team_id = ?1 AND entry_id = ?2 AND sealed_entry_json = ?3",
            params![
                team_id.to_string(),
                new_entry.entry_id.to_string(),
                old_json,
                to_i64(new_entry.base_revision)?,
                serde_json::to_string(new_entry)?,
            ],
        )?;
        Ok(n > 0)
    }
}

/// Insert or raise an entry; returns 1 if the stored row changed.
fn upsert_entry(conn: &rusqlite::Connection, team_id: Uuid, e: &EncryptedEntry) -> Result<usize> {
    Ok(conn.execute(
        "INSERT INTO vault_entries (team_id, entry_id, revision, entry_json)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(team_id, entry_id) DO UPDATE SET
             revision = excluded.revision, entry_json = excluded.entry_json
         WHERE excluded.revision > vault_entries.revision",
        params![
            team_id.to_string(),
            e.entry_id.to_string(),
            to_i64(e.revision)?,
            serde_json::to_string(e)?
        ],
    )?)
}
