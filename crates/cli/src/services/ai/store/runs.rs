use super::*;

impl AiStore {
    /// Record a new run. Starting the same id twice is an error.
    pub fn start_run(&self, run: &RunRecord) -> Result<()> {
        self.db()?.execute(
            "INSERT INTO runs (id, client, on_behalf_of, policy, started, ended, reason)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                run.id,
                run.client,
                run.on_behalf_of,
                run.policy,
                run.started,
                run.ended,
                run.reason
            ],
        )?;
        Ok(())
    }

    /// Mark a run as ended. A run that already ended keeps its first reason.
    pub fn end_run(&self, run_id: &str, reason: &str) -> Result<()> {
        self.db()?.execute(
            "UPDATE runs SET ended = ?2, reason = ?3 WHERE id = ?1 AND ended IS NULL",
            params![run_id, Utc::now().to_rfc3339(), reason],
        )?;
        Ok(())
    }

    pub fn run(&self, run_id: &str) -> Result<Option<RunRecord>> {
        let db = self.db()?;
        let row = db
            .query_row(
                "SELECT id, client, on_behalf_of, policy, started, ended, reason
                 FROM runs WHERE id = ?1",
                params![run_id],
                row_to_run,
            )
            .optional()?;
        Ok(row)
    }

    /// Most recent runs first. `active_only` keeps runs that have not ended.
    pub fn list_runs(&self, active_only: bool, limit: usize) -> Result<Vec<RunRecord>> {
        let db = self.db()?;
        let sql = if active_only {
            "SELECT id, client, on_behalf_of, policy, started, ended, reason
             FROM runs WHERE ended IS NULL ORDER BY started DESC LIMIT ?1"
        } else {
            "SELECT id, client, on_behalf_of, policy, started, ended, reason
             FROM runs ORDER BY started DESC LIMIT ?1"
        };
        let mut stmt = db.prepare(sql)?;
        let rows = stmt
            .query_map(params![limit as i64], row_to_run)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    // ------------------------------------------------------------ pruning

    /// Delete these runs and everything keyed by them (approvals, grants, counters, changes),
    /// in one transaction. Returns the number of runs removed.
    pub fn delete_runs(&self, ids: &[String]) -> Result<usize> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let mut removed = 0;
        for id in ids {
            removed += tx.execute("DELETE FROM runs WHERE id = ?1", params![id])?;
            for table in ["approvals", "grants", "counters", "changes"] {
                tx.execute(
                    &format!("DELETE FROM {table} WHERE run_id = ?1"),
                    params![id],
                )?;
            }
        }
        tx.commit()?;
        Ok(removed)
    }

    /// Delete every row and give the space back (best effort: another process may hold the
    /// database).
    pub fn delete_everything(&self) -> Result<()> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        for table in ["runs", "approvals", "grants", "counters", "changes"] {
            tx.execute(&format!("DELETE FROM {table}"), [])?;
        }
        tx.commit()?;
        let _ = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        let _ = db.execute_batch("VACUUM");
        Ok(())
    }

    // ------------------------------------------------------------ approvals

    /// Count one event of `kind` for the run, now.
    pub fn note(&self, run_id: &str, kind: CounterKind) -> Result<()> {
        let now = Utc::now().timestamp_millis();
        let db = self.db()?;
        db.execute(
            "INSERT INTO counters (run_id, kind, at) VALUES (?1, ?2, ?3)",
            params![run_id, kind.as_str(), now],
        )?;
        // Prune now and then, not on every call.
        if db.last_insert_rowid() % 64 == 0 {
            db.execute(
                "DELETE FROM counters WHERE at < ?1",
                params![now - COUNTER_RETENTION_SECS * 1000],
            )?;
        }
        Ok(())
    }

    /// Events of `kind` for the run in the last `window` (at most an hour is kept).
    pub fn count_within(&self, run_id: &str, kind: CounterKind, window: Duration) -> Result<u32> {
        let since = Utc::now().timestamp_millis() - window.as_millis() as i64;
        let n: i64 = self.db()?.query_row(
            "SELECT COUNT(*) FROM counters WHERE run_id = ?1 AND kind = ?2 AND at >= ?3",
            params![run_id, kind.as_str(), since],
            |r| r.get(0),
        )?;
        Ok(n as u32)
    }

    /// Record an applied change (call this after `apply_change` / `run` / `edit_file`
    /// actually changed something). Feeds the `changes_per_run` budget.
    pub fn note_change(&self, run_id: &str, label: &str) -> Result<()> {
        self.db()?.execute(
            "INSERT INTO changes (run_id, label, at) VALUES (?1, ?2, ?3)",
            params![run_id, label, Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    /// Changes applied so far in a run (never ages out, unlike the rate counters).
    pub fn changes_in_run(&self, run_id: &str) -> Result<u32> {
        let n: i64 = self.db()?.query_row(
            "SELECT COUNT(*) FROM changes WHERE run_id = ?1",
            params![run_id],
            |r| r.get(0),
        )?;
        Ok(n as u32)
    }
}
