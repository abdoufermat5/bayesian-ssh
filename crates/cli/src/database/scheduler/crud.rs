use super::{
    JOB_COLUMNS, RUN_COLUMNS, TARGET_COLUMNS, format_ts, parse_ts, row_to_schedule_run,
    row_to_schedule_run_target, row_to_scheduled_job,
};
use crate::database::Database;
use crate::database::session::next_prefix_bound;
use crate::models::{
    MAX_TARGET_OUTPUT_BYTES, RunStatus, ScheduleRun, ScheduleRunTarget, ScheduledJob,
    cap_and_strip_output,
};
use crate::services::ai::synthesis::ErrorDiagnosisResult;
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, params};
use std::collections::{BTreeSet, HashMap};
use uuid::Uuid;

fn validate_scheduled_job(job: &ScheduledJob) -> Result<(i64, i64)> {
    if job.name.trim().is_empty() {
        bail!("scheduled job name must not be empty");
    }
    if job.name.chars().any(char::is_control) {
        bail!("scheduled job name must not contain control characters");
    }
    if job.timeout_secs == 0 {
        bail!("scheduled job timeout_secs must be greater than 0");
    }
    let timeout_i64 =
        i64::try_from(job.timeout_secs).context("timeout_secs exceeds SQLite INTEGER range")?;
    let backoff_i64 = i64::try_from(job.retry_backoff_secs)
        .context("retry_backoff_secs exceeds SQLite INTEGER range")?;
    Ok((timeout_i64, backoff_i64))
}

impl Database {
    pub fn add_scheduled_job(&self, job: &ScheduledJob) -> Result<()> {
        let (timeout_i64, backoff_i64) = validate_scheduled_job(job)?;
        let duplicate: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM scheduled_jobs WHERE name = ?1)",
            params![job.name],
            |r| r.get(0),
        )?;
        if duplicate {
            bail!("scheduled job '{}' already exists", job.name);
        }

        let action_json = serde_json::to_string(&job.action)?;
        let target_json = serde_json::to_string(&job.target)?;
        let notify_json = serde_json::to_string(&job.notify)?;

        self.conn.execute(
            &format!(
                "INSERT INTO scheduled_jobs ({JOB_COLUMNS})
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23)"
            ),
            params![
                job.id.to_string(),
                job.name,
                job.description,
                job.enabled,
                job.schedule_kind.as_str(),
                job.schedule_expr,
                job.timezone.as_str(),
                job.next_run_at.map(format_ts),
                job.last_run_at.map(format_ts),
                job.action.kind().as_str(),
                action_json,
                target_json,
                job.allow_prod,
                job.allow_destructive,
                job.concurrency_policy.as_str(),
                job.missed_run_policy.as_str(),
                timeout_i64,
                i64::from(job.max_retries),
                backoff_i64,
                job.ai_analysis_mode.as_str(),
                notify_json,
                format_ts(job.created_at),
                format_ts(job.updated_at),
            ],
        )?;
        Ok(())
    }

    pub fn update_scheduled_job(&self, job: &ScheduledJob) -> Result<bool> {
        let (timeout_i64, backoff_i64) = validate_scheduled_job(job)?;
        let id_str = job.id.to_string();
        let duplicate: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM scheduled_jobs WHERE name = ?1 AND id != ?2)",
            params![job.name, id_str],
            |r| r.get(0),
        )?;
        if duplicate {
            bail!("scheduled job '{}' already exists", job.name);
        }

        let action_json = serde_json::to_string(&job.action)?;
        let target_json = serde_json::to_string(&job.target)?;
        let notify_json = serde_json::to_string(&job.notify)?;

        let rows = self.conn.execute(
            "UPDATE scheduled_jobs
             SET name = ?2,
                 description = ?3,
                 enabled = ?4,
                 schedule_kind = ?5,
                 schedule_expr = ?6,
                 timezone = ?7,
                 next_run_at = ?8,
                 last_run_at = ?9,
                 action_kind = ?10,
                 action_json = ?11,
                 target_json = ?12,
                 allow_prod = ?13,
                 allow_destructive = ?14,
                 concurrency_policy = ?15,
                 missed_run_policy = ?16,
                 timeout_secs = ?17,
                 max_retries = ?18,
                 retry_backoff_secs = ?19,
                 ai_analysis_mode = ?20,
                 notify_json = ?21,
                 updated_at = ?22
             WHERE id = ?1",
            params![
                id_str,
                job.name,
                job.description,
                job.enabled,
                job.schedule_kind.as_str(),
                job.schedule_expr,
                job.timezone.as_str(),
                job.next_run_at.map(format_ts),
                job.last_run_at.map(format_ts),
                job.action.kind().as_str(),
                action_json,
                target_json,
                job.allow_prod,
                job.allow_destructive,
                job.concurrency_policy.as_str(),
                job.missed_run_policy.as_str(),
                timeout_i64,
                i64::from(job.max_retries),
                backoff_i64,
                job.ai_analysis_mode.as_str(),
                notify_json,
                format_ts(Utc::now()),
            ],
        )?;
        Ok(rows > 0)
    }

    pub fn set_scheduled_job_enabled(
        &self,
        name_or_id: &str,
        enabled: bool,
        next_run_at: Option<DateTime<Utc>>,
    ) -> Result<bool> {
        let rows = self.conn.execute(
            "UPDATE scheduled_jobs
             SET enabled = ?2,
                 next_run_at = ?3,
                 updated_at = ?4
             WHERE id = ?1 OR name = ?1",
            params![
                name_or_id,
                enabled,
                next_run_at.map(format_ts),
                format_ts(Utc::now()),
            ],
        )?;
        Ok(rows > 0)
    }

    pub fn remove_scheduled_job(&self, name_or_id: &str) -> Result<Option<Uuid>> {
        self.with_immediate_tx(|| {
            let id_str: Option<String> = self
                .conn
                .query_row(
                    "SELECT id FROM scheduled_jobs WHERE id = ?1 OR name = ?1",
                    params![name_or_id],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(id_str) = id_str else {
                return Ok(None);
            };
            let id = Uuid::parse_str(&id_str)?;
            self.conn
                .execute("DELETE FROM scheduled_jobs WHERE id = ?1", params![id_str])?;
            Ok(Some(id))
        })
    }

    pub fn scheduled_job(&self, name_or_id: &str) -> Result<Option<ScheduledJob>> {
        let sql = format!("SELECT {JOB_COLUMNS} FROM scheduled_jobs WHERE id = ?1 OR name = ?1");
        let mut stmt = self.conn.prepare(&sql)?;
        let job = stmt
            .query_row(params![name_or_id], row_to_scheduled_job)
            .optional()?;
        Ok(job)
    }

    pub fn list_scheduled_jobs(&self) -> Result<Vec<ScheduledJob>> {
        let sql = format!("SELECT {JOB_COLUMNS} FROM scheduled_jobs ORDER BY name ASC");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], row_to_scheduled_job)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    pub fn insert_schedule_run(&self, run: &ScheduleRun) -> Result<()> {
        super::insert_run_tx(&self.conn, run)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "maps 1:1 to schedule_runs update columns per SPEC §4.3"
    )]
    pub fn finish_schedule_run(
        &self,
        run_id: Uuid,
        status: RunStatus,
        finished_at: DateTime<Utc>,
        duration_ms: i64,
        summary: &str,
        ai_diagnosis: Option<&ErrorDiagnosisResult>,
        error_message: Option<&str>,
    ) -> Result<()> {
        let ai_json = ai_diagnosis.map(serde_json::to_string).transpose()?;
        self.conn.execute(
            "UPDATE schedule_runs
             SET status = ?2,
                 lease_expires_at = NULL,
                 finished_at = ?3,
                 duration_ms = ?4,
                 summary = ?5,
                 ai_diagnosis_json = ?6,
                 error_message = ?7
             WHERE id = ?1",
            params![
                run_id.to_string(),
                status.as_str(),
                format_ts(finished_at),
                duration_ms,
                summary,
                ai_json,
                error_message,
            ],
        )?;
        Ok(())
    }

    pub fn record_schedule_run_target(&self, target: &ScheduleRunTarget) -> Result<()> {
        let (stdout_text, stdout_trunc) =
            cap_and_strip_output(target.stdout_text.as_bytes(), MAX_TARGET_OUTPUT_BYTES);
        let (stderr_text, stderr_trunc) =
            cap_and_strip_output(target.stderr_text.as_bytes(), MAX_TARGET_OUTPUT_BYTES);
        let truncated = target.truncated || stdout_trunc || stderr_trunc;

        self.conn.execute(
            &format!(
                "INSERT INTO schedule_run_targets ({TARGET_COLUMNS})
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"
            ),
            params![
                target.id.to_string(),
                target.run_id.to_string(),
                target.target_name,
                target.connection_id.map(|id| id.to_string()),
                target.status.as_str(),
                target.exit_code,
                target.duration_ms,
                stdout_text,
                stderr_text,
                truncated,
            ],
        )?;
        Ok(())
    }

    pub fn schedule_run(&self, run_id: &str) -> Result<Option<ScheduleRun>> {
        let trimmed = run_id.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        if let Ok(uuid) = Uuid::parse_str(trimmed) {
            let sql = format!("SELECT {RUN_COLUMNS} FROM schedule_runs WHERE id = ?1");
            let mut stmt = self.conn.prepare(&sql)?;
            return stmt
                .query_row(params![uuid.to_string()], row_to_schedule_run)
                .optional()
                .map_err(Into::into);
        }

        let normalized = trimmed.to_lowercase();
        let matches: Vec<ScheduleRun> = if let Some(upper) = next_prefix_bound(&normalized) {
            let sql = format!(
                "SELECT {RUN_COLUMNS} FROM schedule_runs
                 WHERE id >= ?1 AND id < ?2
                 ORDER BY id ASC
                 LIMIT 2"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(params![normalized, upper], row_to_schedule_run)?;
            rows.collect::<rusqlite::Result<_>>()?
        } else {
            let sql = format!(
                "SELECT {RUN_COLUMNS} FROM schedule_runs
                 WHERE id >= ?1
                 ORDER BY id ASC
                 LIMIT 2"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(params![normalized], row_to_schedule_run)?;
            rows.collect::<rusqlite::Result<_>>()?
        };

        let mut iter = matches.into_iter();
        match (iter.next(), iter.next()) {
            (None, _) => Ok(None),
            (Some(run), None) => Ok(Some(run)),
            (Some(first), Some(second)) => {
                bail!(
                    "ambiguous schedule run ID prefix '{}'; matches {} and {}",
                    trimmed,
                    first.id,
                    second.id
                );
            }
        }
    }

    pub fn list_schedule_runs(
        &self,
        job_id: Option<Uuid>,
        limit: usize,
    ) -> Result<Vec<ScheduleRun>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
        match job_id {
            Some(jid) => {
                let sql = format!(
                    "SELECT {RUN_COLUMNS} FROM schedule_runs
                     WHERE job_id = ?1
                     ORDER BY started_at DESC, rowid DESC
                     LIMIT ?2"
                );
                let mut stmt = self.conn.prepare(&sql)?;
                let rows =
                    stmt.query_map(params![jid.to_string(), limit_i64], row_to_schedule_run)?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(Into::into)
            }
            None => {
                let sql = format!(
                    "SELECT {RUN_COLUMNS} FROM schedule_runs
                     ORDER BY started_at DESC, rowid DESC
                     LIMIT ?1"
                );
                let mut stmt = self.conn.prepare(&sql)?;
                let rows = stmt.query_map(params![limit_i64], row_to_schedule_run)?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(Into::into)
            }
        }
    }

    pub fn list_schedule_run_targets(&self, run_id: Uuid) -> Result<Vec<ScheduleRunTarget>> {
        let sql = format!(
            "SELECT {TARGET_COLUMNS} FROM schedule_run_targets
             WHERE run_id = ?1
             ORDER BY target_name ASC, id ASC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![run_id.to_string()], row_to_schedule_run_target)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    pub fn latest_runs_by_job(&self) -> Result<HashMap<Uuid, ScheduleRun>> {
        let sql = format!(
            "SELECT {RUN_COLUMNS} FROM (
                 SELECT {RUN_COLUMNS},
                        ROW_NUMBER() OVER (
                            PARTITION BY job_id
                            ORDER BY started_at DESC, rowid DESC
                        ) AS rn
                 FROM schedule_runs
             )
             WHERE rn = 1"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], row_to_schedule_run)?;
        let mut out = HashMap::new();
        for row in rows {
            let run = row?;
            out.insert(run.job_id, run);
        }
        Ok(out)
    }

    pub fn active_runner_ids(&self, now_utc: DateTime<Utc>) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT runner_id, lease_expires_at
             FROM schedule_runs
             WHERE status = 'running'",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })?;
        let mut runners = BTreeSet::new();
        for row in rows {
            let (runner_id, exp_opt) = row?;
            let active = match exp_opt {
                None => true,
                Some(raw) => parse_ts(&raw).is_ok_and(|exp| exp >= now_utc),
            };
            if active {
                runners.insert(runner_id);
            }
        }
        Ok(runners.into_iter().collect())
    }
}
