use super::Database;
use crate::models::Connection;
use anyhow::Result;

pub(super) const SCHEMA_VERSION: i32 = 16;

impl Database {
    pub(super) fn current_schema_version(&self) -> Result<i32> {
        // user_version is the standard SQLite PRAGMA for schema versioning.
        let v: i32 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        Ok(v)
    }

    pub(super) fn set_schema_version(&self, version: i32) -> Result<()> {
        // PRAGMA does not support bound parameters, so format the int
        // directly. `version` is always an i32 from a constant, never user input.
        let sql = format!("PRAGMA user_version = {version}");
        self.conn.execute_batch(&sql)?;
        Ok(())
    }

    pub(super) fn apply_migrations(&self) -> Result<()> {
        let current = self.current_schema_version()?;
        if current > SCHEMA_VERSION {
            anyhow::bail!(
                "database schema version {current} is newer than this build supports \
                 ({SCHEMA_VERSION}); upgrade bayesian-ssh"
            );
        }

        if current < 1 {
            self.migrate_v1_create_core_tables()?;
            self.set_schema_version(1)?;
        }
        if current < 2 {
            self.migrate_v2_add_sessions_transport()?;
            self.set_schema_version(2)?;
        }
        if current < 3 {
            self.migrate_v3_create_tags_and_status()?;
            self.set_schema_version(3)?;
        }
        if current < 4 {
            self.migrate_v4_purge_orphans()?;
            self.set_schema_version(4)?;
        }
        if current < 5 {
            self.migrate_v5_session_recordings()?;
            self.set_schema_version(5)?;
        }
        if current < 6 {
            self.migrate_v6_session_context()?;
            self.set_schema_version(6)?;
        }
        if current < 7 {
            self.migrate_v7_inventory_sources()?;
            self.set_schema_version(7)?;
        }
        if current < 8 {
            self.migrate_v8_teams_tables()?;
            self.set_schema_version(8)?;
        }
        if current < 9 {
            self.migrate_v9_teams_trust()?;
            self.set_schema_version(9)?;
        }
        if current < 10 {
            self.migrate_v10_sessions_target()?;
            self.set_schema_version(10)?;
        }
        if current < 11 {
            self.migrate_v11_forward_agent()?;
            self.set_schema_version(11)?;
        }
        if current < 12 {
            self.migrate_v12_perf_indexes()?;
            self.set_schema_version(12)?;
        }
        if current < 13 {
            self.migrate_v13_richer_context()?;
            self.set_schema_version(13)?;
        }
        if current < 14 {
            self.migrate_v14_operator_primitives()?;
            self.set_schema_version(14)?;
        }
        if current < 15 {
            self.migrate_v15_console_and_overrides()?;
            self.set_schema_version(15)?;
        }
        if current < 16 {
            self.migrate_v16_scheduler()?;
            self.set_schema_version(16)?;
        }
        Ok(())
    }

    pub(super) fn migrate_v1_create_core_tables(&self) -> Result<()> {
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

    pub(super) fn migrate_v2_add_sessions_transport(&self) -> Result<()> {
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

    pub(super) fn migrate_v3_create_tags_and_status(&self) -> Result<()> {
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
    pub(super) fn migrate_v4_purge_orphans(&self) -> Result<()> {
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
    pub(super) fn migrate_v5_session_recordings(&self) -> Result<()> {
        self.conn.execute_batch(
            "ALTER TABLE sessions ADD COLUMN recording_path TEXT;
             CREATE VIRTUAL TABLE IF NOT EXISTS session_text
                 USING fts5(session_id UNINDEXED, content, tokenize = 'unicode61');",
        )?;
        Ok(())
    }

    /// v6: launch context of each session, for predictive ranking.
    pub(super) fn migrate_v6_session_context(&self) -> Result<()> {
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
    pub(super) fn migrate_v7_inventory_sources(&self) -> Result<()> {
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
    pub(super) fn migrate_v8_teams_tables(&self) -> Result<()> {
        self.conn
            .execute_batch(crate::services::teams::store::SCHEMA_V8)?;
        Ok(())
    }

    /// Teams identity, known author keys, admin-approved devices, and
    /// session events waiting to be signed.
    pub(super) fn migrate_v9_teams_trust(&self) -> Result<()> {
        self.conn
            .execute_batch(crate::services::teams::session::SCHEMA_V9)?;
        Ok(())
    }

    /// v10: a session keeps what it connected to. `target` is `user@host:port`
    /// at connect time, and `connection_id` may be NULL: a direct connection
    /// to a host that isn't saved, or a host removed since. SQLite can't drop
    /// NOT NULL in place, so the table is rebuilt; `create_indexes` puts the
    /// indexes back.
    pub(super) fn migrate_v10_sessions_target(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE sessions_v10 (
                id TEXT PRIMARY KEY,
                connection_id TEXT,
                target TEXT,
                started_at TEXT NOT NULL,
                ended_at TEXT,
                status TEXT NOT NULL,
                pid INTEGER,
                exit_code INTEGER,
                transport TEXT,
                status_kind TEXT,
                recording_path TEXT,
                cwd TEXT,
                git_root TEXT,
                prev_connection_id TEXT,
                local_hour INTEGER,
                local_weekday INTEGER,
                FOREIGN KEY (connection_id) REFERENCES connections (id)
             );
             INSERT INTO sessions_v10 (id, connection_id, target, started_at, ended_at, status, pid,
                                       exit_code, transport, status_kind, recording_path, cwd,
                                       git_root, prev_connection_id, local_hour, local_weekday)
             SELECT s.id, c.id, c.user || '@' || c.host || ':' || c.port, s.started_at, s.ended_at,
                    s.status, s.pid, s.exit_code, s.transport, s.status_kind, s.recording_path,
                    s.cwd, s.git_root, s.prev_connection_id, s.local_hour, s.local_weekday
             FROM sessions s
             LEFT JOIN connections c ON c.id = s.connection_id;
             DROP TABLE sessions;
             ALTER TABLE sessions_v10 RENAME TO sessions;",
        )?;
        Ok(())
    }

    /// v11: agent forwarding becomes an explicit per-connection setting, and a
    /// team sync records the route changes it made until the user confirms
    /// them.
    ///
    /// Local Kerberos connections used to get `-A` implicitly: they keep
    /// forwarding so the owner's bastion setups keep working. Connections
    /// owned by a source (Teams, cloud inventories) start without it.
    pub(super) fn migrate_v11_forward_agent(&self) -> Result<()> {
        self.conn.execute_batch(
            "ALTER TABLE connections ADD COLUMN forward_agent BOOLEAN NOT NULL DEFAULT 0;
             ALTER TABLE connections ADD COLUMN pending_change TEXT;
             UPDATE connections SET forward_agent = 1
                 WHERE use_kerberos = 1 AND source_id IS NULL;",
        )?;
        Ok(())
    }

    /// v12: add partial/composite session indexes for active-session, recording
    /// retention, and Bayesian aggregate queries, and drop the redundant
    /// `idx_connections_name` (already covered by the `UNIQUE` constraint).
    pub(super) fn migrate_v12_perf_indexes(&self) -> Result<()> {
        self.conn.execute_batch(
            "DROP INDEX IF EXISTS idx_connections_name;
             CREATE INDEX IF NOT EXISTS idx_sessions_open
                 ON sessions(started_at DESC) WHERE ended_at IS NULL;
             CREATE INDEX IF NOT EXISTS idx_sessions_recorded
                 ON sessions(started_at) WHERE recording_path IS NOT NULL;
             CREATE INDEX IF NOT EXISTS idx_sessions_conn_started
                 ON sessions(connection_id, started_at);",
        )?;
        Ok(())
    }

    pub(super) fn migrate_v13_richer_context(&self) -> Result<()> {
        self.conn.execute_batch(
            "ALTER TABLE sessions ADD COLUMN git_branch TEXT;
             ALTER TABLE sessions ADD COLUMN network_context TEXT;",
        )?;
        Ok(())
    }

    /// v14: add additive operator primitive tables (`tunnels`, `snippets`, `workspaces`).
    fn migrate_v14_operator_primitives(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS tunnels (
                 id TEXT PRIMARY KEY,
                 name TEXT NOT NULL UNIQUE,
                 connection_id TEXT NOT NULL REFERENCES connections(id) ON DELETE CASCADE,
                 kind TEXT NOT NULL CHECK(kind IN ('local', 'remote', 'dynamic')),
                 bind_host TEXT NOT NULL,
                 bind_port INTEGER NOT NULL,
                 remote_host TEXT,
                 remote_port INTEGER,
                 auto_reconnect BOOLEAN NOT NULL DEFAULT 0,
                 description TEXT,
                 created_at TEXT NOT NULL,
                 updated_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS snippets (
                 id TEXT PRIMARY KEY,
                 name TEXT NOT NULL UNIQUE,
                 description TEXT,
                 body TEXT NOT NULL,
                 params_json TEXT NOT NULL DEFAULT '[]',
                 tags_json TEXT NOT NULL DEFAULT '[]',
                 risk TEXT NOT NULL DEFAULT 'readonly'
                     CHECK(risk IN ('readonly', 'mutating', 'destructive')),
                 usage_count INTEGER NOT NULL DEFAULT 0,
                 last_used TEXT,
                 created_at TEXT NOT NULL,
                 updated_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS workspaces (
                 id TEXT PRIMARY KEY,
                 name TEXT NOT NULL UNIQUE,
                 description TEXT,
                 layout_json TEXT NOT NULL,
                 created_at TEXT NOT NULL,
                 updated_at TEXT NOT NULL
             );",
        )?;
        Ok(())
    }

    /// v15: console URIs, provider metadata JSON, and per-field local override tracking.
    pub(super) fn migrate_v15_console_and_overrides(&self) -> Result<()> {
        self.conn.execute_batch(
            "ALTER TABLE connections ADD COLUMN console_uri TEXT;
             ALTER TABLE connections ADD COLUMN provider_meta TEXT;
             ALTER TABLE connections ADD COLUMN local_overrides TEXT NOT NULL DEFAULT '[]';",
        )?;
        Ok(())
    }

    /// v16: scheduler jobs, runs, and per-target execution records.
    pub(super) fn migrate_v16_scheduler(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS scheduled_jobs (
                 id TEXT PRIMARY KEY,
                 name TEXT NOT NULL UNIQUE,
                 description TEXT NOT NULL DEFAULT '',
                 enabled INTEGER NOT NULL DEFAULT 1,
                 schedule_kind TEXT NOT NULL CHECK(schedule_kind IN ('cron', 'preset', 'once')),
                 schedule_expr TEXT NOT NULL,
                 timezone TEXT NOT NULL DEFAULT 'local' CHECK(timezone IN ('local', 'utc')),
                 next_run_at TEXT,
                 last_run_at TEXT,
                 action_kind TEXT NOT NULL CHECK(action_kind IN (
                     'snippet', 'command', 'inventory_sync', 'pqc_audit',
                     'vault_backup', 'tunnel_health', 'ai_summary'
                 )),
                 action_json TEXT NOT NULL,
                 target_json TEXT NOT NULL,
                 allow_prod INTEGER NOT NULL DEFAULT 0,
                 allow_destructive INTEGER NOT NULL DEFAULT 0,
                 concurrency_policy TEXT NOT NULL DEFAULT 'skip'
                     CHECK(concurrency_policy IN ('skip', 'queue', 'cancel_previous')),
                 missed_run_policy TEXT NOT NULL DEFAULT 'skip'
                     CHECK(missed_run_policy IN ('skip', 'run_once_on_wake')),
                 timeout_secs INTEGER NOT NULL DEFAULT 300,
                 max_retries INTEGER NOT NULL DEFAULT 0,
                 retry_backoff_secs INTEGER NOT NULL DEFAULT 30,
                 ai_analysis_mode TEXT NOT NULL DEFAULT 'off'
                     CHECK(ai_analysis_mode IN ('off', 'on_failure', 'always')),
                 notify_json TEXT NOT NULL DEFAULT '{}',
                 created_at TEXT NOT NULL,
                 updated_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS schedule_runs (
                 id TEXT PRIMARY KEY,
                 job_id TEXT NOT NULL REFERENCES scheduled_jobs(id) ON DELETE CASCADE,
                 trigger_kind TEXT NOT NULL
                     CHECK(trigger_kind IN ('scheduled', 'manual', 'dry_run', 'wake_catchup', 'mcp')),
                 status TEXT NOT NULL CHECK(status IN (
                     'queued', 'running', 'succeeded', 'partial_failure', 'failed',
                     'timed_out', 'cancelled', 'skipped_overlap', 'blocked_guardrail'
                 )),
                 attempt INTEGER NOT NULL DEFAULT 1,
                 runner_id TEXT NOT NULL,
                 lease_expires_at TEXT,
                 started_at TEXT NOT NULL,
                 finished_at TEXT,
                 duration_ms INTEGER,
                 summary TEXT NOT NULL DEFAULT '',
                 ai_diagnosis_json TEXT,
                 error_message TEXT
             );
             CREATE TABLE IF NOT EXISTS schedule_run_targets (
                 id TEXT PRIMARY KEY,
                 run_id TEXT NOT NULL REFERENCES schedule_runs(id) ON DELETE CASCADE,
                 target_name TEXT NOT NULL,
                 connection_id TEXT,
                 status TEXT NOT NULL CHECK(status IN (
                     'succeeded', 'failed', 'timed_out', 'auth_required',
                     'pending_change_blocked', 'prod_blocked', 'dry_run'
                 )),
                 exit_code INTEGER,
                 duration_ms INTEGER,
                 stdout_text TEXT NOT NULL DEFAULT '',
                 stderr_text TEXT NOT NULL DEFAULT '',
                 truncated INTEGER NOT NULL DEFAULT 0
             );
             CREATE INDEX IF NOT EXISTS idx_scheduled_jobs_due
                 ON scheduled_jobs(enabled, next_run_at);
             CREATE INDEX IF NOT EXISTS idx_schedule_runs_job_started
                 ON schedule_runs(job_id, started_at DESC);
             CREATE INDEX IF NOT EXISTS idx_schedule_runs_lease
                 ON schedule_runs(status, lease_expires_at);
             CREATE INDEX IF NOT EXISTS idx_schedule_run_targets_run
                 ON schedule_run_targets(run_id);",
        )?;
        Ok(())
    }

    pub(super) fn create_indexes(&self) -> Result<()> {
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_connections_host ON connections(host)",
            [],
        )?;
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_connections_last_used ON connections(last_used)",
            [],
        )?;
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_sessions_connection_id ON sessions(connection_id)",
            [],
        )?;
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_aliases_connection_id ON aliases(connection_id)",
            [],
        )?;
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_sessions_started_at ON sessions(started_at)",
            [],
        )?;
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_sessions_exit_code ON sessions(exit_code)",
            [],
        )?;
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_sessions_status_kind ON sessions(status_kind)",
            [],
        )?;
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_connections_created_at ON connections(created_at)",
            [],
        )?;
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_connection_tags_tag ON connection_tags(tag)",
            [],
        )?;
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_sessions_git_root ON sessions(git_root)",
            [],
        )?;
        self.conn.execute(
            "CREATE UNIQUE INDEX IF NOT EXISTS idx_connections_source_external
                 ON connections(source_id, external_id) WHERE source_id IS NOT NULL",
            [],
        )?;
        // Index on sessions.pid; existing databases already carry it.
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_sessions_pid ON sessions(pid)",
            [],
        )?;
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_sessions_open ON sessions(started_at DESC) WHERE ended_at IS NULL",
            [],
        )?;
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_sessions_recorded ON sessions(started_at) WHERE recording_path IS NOT NULL",
            [],
        )?;
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_sessions_conn_started ON sessions(connection_id, started_at)",
            [],
        )?;
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_tunnels_connection_id ON tunnels(connection_id)",
            [],
        )?;
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_snippets_usage ON snippets(usage_count DESC, last_used DESC)",
            [],
        )?;
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_scheduled_jobs_due ON scheduled_jobs(enabled, next_run_at)",
            [],
        )?;
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_schedule_runs_job_started ON schedule_runs(job_id, started_at DESC)",
            [],
        )?;
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_schedule_runs_lease ON schedule_runs(status, lease_expires_at)",
            [],
        )?;
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_schedule_run_targets_run ON schedule_run_targets(run_id)",
            [],
        )?;
        Ok(())
    }
}
