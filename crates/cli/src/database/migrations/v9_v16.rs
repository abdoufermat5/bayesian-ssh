use crate::database::Database;
use anyhow::Result;

impl Database {
    /// Teams identity, known author keys, admin-approved devices, and
    /// session events waiting to be signed.
    pub(in crate::database) fn migrate_v9_teams_trust(&self) -> Result<()> {
        self.conn
            .execute_batch(crate::services::teams::session::SCHEMA_V9)?;
        Ok(())
    }

    /// v10: a session keeps what it connected to. `target` is `user@host:port`
    /// at connect time, and `connection_id` may be NULL: a direct connection
    /// to a host that isn't saved, or a host removed since. SQLite can't drop
    /// NOT NULL in place, so the table is rebuilt; `create_indexes` puts the
    /// indexes back.
    pub(in crate::database) fn migrate_v10_sessions_target(&self) -> Result<()> {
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
    pub(in crate::database) fn migrate_v11_forward_agent(&self) -> Result<()> {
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
    pub(in crate::database) fn migrate_v12_perf_indexes(&self) -> Result<()> {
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

    pub(in crate::database) fn migrate_v13_richer_context(&self) -> Result<()> {
        self.conn.execute_batch(
            "ALTER TABLE sessions ADD COLUMN git_branch TEXT;
             ALTER TABLE sessions ADD COLUMN network_context TEXT;",
        )?;
        Ok(())
    }

    /// v14: add additive operator primitive tables (`tunnels`, `snippets`, `workspaces`).
    pub(in crate::database) fn migrate_v14_operator_primitives(&self) -> Result<()> {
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
    pub(in crate::database) fn migrate_v15_console_and_overrides(&self) -> Result<()> {
        self.conn.execute_batch(
            "ALTER TABLE connections ADD COLUMN console_uri TEXT;
             ALTER TABLE connections ADD COLUMN provider_meta TEXT;
             ALTER TABLE connections ADD COLUMN local_overrides TEXT NOT NULL DEFAULT '[]';",
        )?;
        Ok(())
    }

    /// v16: scheduler jobs, runs, and per-target execution records.
    pub(in crate::database) fn migrate_v16_scheduler(&self) -> Result<()> {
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
}
