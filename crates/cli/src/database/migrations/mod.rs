mod v1_v8;
mod v9_v16;

use super::Database;
use anyhow::Result;

pub(super) const SCHEMA_VERSION: i32 = 16;

impl Database {
    pub(in crate::database) fn current_schema_version(&self) -> Result<i32> {
        // user_version is the standard SQLite PRAGMA for schema versioning.
        let v: i32 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        Ok(v)
    }

    pub(in crate::database) fn set_schema_version(&self, version: i32) -> Result<()> {
        // PRAGMA does not support bound parameters, so format the int
        // directly. `version` is always an i32 from a constant, never user input.
        let sql = format!("PRAGMA user_version = {version}");
        self.conn.execute_batch(&sql)?;
        Ok(())
    }

    pub(in crate::database) fn apply_migrations(&self) -> Result<()> {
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

    pub(in crate::database) fn create_indexes(&self) -> Result<()> {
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
