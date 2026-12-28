use crate::database::Database;
use crate::models::Connection;
use anyhow::Result;

impl Database {
    pub(in crate::database) fn migrate_v1_create_core_tables(&self) -> Result<()> {
        self.conn.execute(
            "CREATE TABLE IF NOT EXISTS connections (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL UNIQUE,
                host TEXT NOT NULL,
                user TEXT NOT NULL,
                port INTEGER NOT NULL,
                bastion TEXT,
                bastion_user TEXT,
                use_kerberos BOOLEAN NOT NULL,
                key_path TEXT,
                created_at TEXT NOT NULL,
                last_used TEXT,
                tags TEXT NOT NULL DEFAULT '[]'
            )",
            [],
        )?;

        self.conn.execute(
            "CREATE TABLE IF NOT EXISTS sessions (
                id TEXT PRIMARY KEY,
                connection_id TEXT NOT NULL,
                started_at TEXT NOT NULL,
                ended_at TEXT,
                status TEXT NOT NULL,
                pid INTEGER,
                exit_code INTEGER,
                transport TEXT,
                FOREIGN KEY (connection_id) REFERENCES connections (id)
            )",
            [],
        )?;

        self.conn.execute(
            "CREATE TABLE IF NOT EXISTS aliases (
                alias TEXT PRIMARY KEY,
                connection_id TEXT NOT NULL,
                created_at TEXT NOT NULL,
                FOREIGN KEY (connection_id) REFERENCES connections (id) ON DELETE CASCADE
            )",
            [],
        )?;
        Ok(())
    }

    pub(in crate::database) fn migrate_v2_add_sessions_transport(&self) -> Result<()> {
        // The PRAGMA check ensures we only ALTER if the column is missing.
        let has_col: bool = {
            let mut stmt = self.conn.prepare("PRAGMA table_info(sessions)")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
            let names: Vec<String> = rows.filter_map(Result::ok).collect();
            names.iter().any(|n| n == "transport")
        };
        if !has_col {
            self.conn
                .execute("ALTER TABLE sessions ADD COLUMN transport TEXT", [])?;
        }
        Ok(())
    }

    pub(in crate::database) fn migrate_v3_create_tags_and_status(&self) -> Result<()> {
        // New normalized tags table.
        self.conn.execute(
            "CREATE TABLE IF NOT EXISTS connection_tags (
                connection_id TEXT NOT NULL,
                tag TEXT NOT NULL,
                PRIMARY KEY (connection_id, tag),
                FOREIGN KEY (connection_id) REFERENCES connections (id) ON DELETE CASCADE
            )",
            [],
        )?;

        // Add a structured status discriminator so we can query sessions
        // by outcome without parsing JSON. We keep the JSON column for
        // backward compatibility with existing readers.
        let needs_alter = {
            let mut stmt = self.conn.prepare("PRAGMA table_info(sessions)")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
            let names: Vec<String> = rows.filter_map(Result::ok).collect();
            !names.iter().any(|n| n == "status_kind")
        };
        if needs_alter {
            self.conn
                .execute("ALTER TABLE sessions ADD COLUMN status_kind TEXT", [])?;
        }
        // Backfill: derive status_kind from the JSON for existing rows.
        self.conn.execute(
            "UPDATE sessions
             SET status_kind = CASE
                 WHEN status LIKE '%\"Active\"%' THEN 'active'
                 WHEN status LIKE '%\"Disconnected\"%' THEN 'disconnected'
                 WHEN status LIKE '%\"Terminated\"%' THEN 'terminated'
                 WHEN status LIKE '%\"Starting\"%' THEN 'starting'
                 WHEN status LIKE '%\"Error%' THEN 'error'
                 ELSE 'unknown'
             END
             WHERE status_kind IS NULL",
            [],
        )?;
        // One-time copy of the legacy JSON `tags` column into the new
        // table. This must NOT run on every open: once `connection_tags`
        // is authoritative, a connection whose tags were all removed would
        // otherwise get its stale JSON tags resurrected.
        self.backfill_tags_table()?;
        Ok(())
    }

    fn backfill_tags_table(&self) -> Result<()> {
        let mut stmt = self.conn.prepare(
            "SELECT id, tags FROM connections
             WHERE tags IS NOT NULL AND tags != '[]' AND id NOT IN
                 (SELECT DISTINCT connection_id FROM connection_tags)",
        )?;
        let mut rows = stmt.query([])?;
        let mut to_migrate: Vec<(String, Vec<String>)> = Vec::new();
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let tags_json: String = row.get(1)?;
            let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
            if !tags.is_empty() {
                to_migrate.push((id, tags));
            }
        }
        for (id, tags) in to_migrate {
            for tag in tags.iter().filter_map(|t| Connection::normalize_tag(t)) {
                self.conn.execute(
                    "INSERT OR IGNORE INTO connection_tags (connection_id, tag) VALUES (?, ?)",
                    rusqlite::params![id, tag],
                )?;
            }
        }
        Ok(())
    }

    /// Foreign keys are not enforced (SQLite's default), so the
    /// `ON DELETE CASCADE` clauses never fired: removing a connection left
    /// its aliases and tags behind (skewing tag stats and keeping dead
    /// aliases reserved). `remove_connection` now deletes them explicitly;
    /// this cleans up rows orphaned by earlier versions.
    pub(in crate::database) fn migrate_v4_purge_orphans(&self) -> Result<()> {
        self.conn.execute_batch(
            "DELETE FROM connection_tags
                 WHERE connection_id NOT IN (SELECT id FROM connections);
             DELETE FROM aliases
                 WHERE connection_id NOT IN (SELECT id FROM connections);",
        )?;
        Ok(())
    }

    /// v5: recorded sessions. `session_text` is an FTS5 index over the
    /// ANSI-stripped output of each recording, for `history --grep`.
    pub(in crate::database) fn migrate_v5_session_recordings(&self) -> Result<()> {
        self.conn.execute_batch(
            "ALTER TABLE sessions ADD COLUMN recording_path TEXT;
             CREATE VIRTUAL TABLE IF NOT EXISTS session_text
                 USING fts5(session_id UNINDEXED, content, tokenize = 'unicode61');",
        )?;
        Ok(())
    }

    /// v6: launch context of each session, for predictive ranking.
    pub(in crate::database) fn migrate_v6_session_context(&self) -> Result<()> {
        self.conn.execute_batch(
            "ALTER TABLE sessions ADD COLUMN cwd TEXT;
             ALTER TABLE sessions ADD COLUMN git_root TEXT;
             ALTER TABLE sessions ADD COLUMN prev_connection_id TEXT;
             ALTER TABLE sessions ADD COLUMN local_hour INTEGER;
             ALTER TABLE sessions ADD COLUMN local_weekday INTEGER;",
        )?;
        Ok(())
    }

    /// v7: inventory sources. Connections pulled from a source carry its id
    /// and the host's stable id inside it, so a resync updates the same row.
    pub(in crate::database) fn migrate_v7_inventory_sources(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS sources (
                 id TEXT PRIMARY KEY,
                 name TEXT NOT NULL UNIQUE,
                 kind TEXT NOT NULL,
                 config TEXT NOT NULL DEFAULT '{}',
                 created_at TEXT NOT NULL,
                 last_sync_at TEXT,
                 last_sync_error TEXT
             );
             ALTER TABLE connections ADD COLUMN source_id TEXT;
             ALTER TABLE connections ADD COLUMN external_id TEXT;
             ALTER TABLE connections ADD COLUMN stale_since TEXT;",
        )?;
        Ok(())
    }

    /// v8: bssh Teams. Encrypted vault copy, wrapped keys, sync outbox and the
    /// audit chain. No plaintext and no unwrapped key is ever stored here.
    pub(in crate::database) fn migrate_v8_teams_tables(&self) -> Result<()> {
        self.conn
            .execute_batch(crate::services::teams::store::SCHEMA_V8)?;
        Ok(())
    }
}
