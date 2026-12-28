mod claim;
mod crud;

pub use claim::{ClaimCycleOutcome, ClaimedJobRun, ManualClaimOutcome};

use crate::database::Database;
use crate::models::{
    AiAnalysisMode, ConcurrencyPolicy, JobAction, MissedRunPolicy, NotifyPolicy, RunStatus,
    ScheduleKind, ScheduleRun, ScheduleRunTarget, ScheduleTimezone, ScheduledJob, TargetRunStatus,
    TargetSelector, TriggerKind,
};
use crate::services::ai::synthesis::ErrorDiagnosisResult;
use anyhow::Result;
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::Row;
use rusqlite::types::Type;
use serde::de::DeserializeOwned;
use uuid::Uuid;

pub(super) const JOB_COLUMNS: &str = "id, name, description, enabled, schedule_kind, \
    schedule_expr, timezone, next_run_at, last_run_at, action_kind, action_json, \
    target_json, allow_prod, allow_destructive, concurrency_policy, missed_run_policy, \
    timeout_secs, max_retries, retry_backoff_secs, ai_analysis_mode, notify_json, \
    created_at, updated_at";

pub(super) const RUN_COLUMNS: &str = "id, job_id, trigger_kind, status, attempt, runner_id, \
    lease_expires_at, started_at, finished_at, duration_ms, summary, ai_diagnosis_json, \
    error_message";

pub(super) const TARGET_COLUMNS: &str = "id, run_id, target_name, connection_id, status, \
    exit_code, duration_ms, stdout_text, stderr_text, truncated";

impl Database {
    pub(super) fn with_immediate_tx<T, F>(&self, f: F) -> Result<T>
    where
        F: FnOnce() -> Result<T>,
    {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        match f() {
            Ok(val) => {
                if let Err(err) = self.conn.execute_batch("COMMIT") {
                    let _ = self.conn.execute_batch("ROLLBACK");
                    return Err(err.into());
                }
                Ok(val)
            }
            Err(err) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }
}

pub(super) fn format_ts(ts: DateTime<Utc>) -> String {
    ts.to_rfc3339_opts(SecondsFormat::Nanos, true)
}

pub(super) fn parse_ts(s: &str) -> Result<DateTime<Utc>, chrono::ParseError> {
    DateTime::parse_from_rfc3339(s).map(|dt| dt.with_timezone(&Utc))
}

fn col_err<E>(col: usize, err: E) -> rusqlite::Error
where
    E: std::error::Error + Send + Sync + 'static,
{
    rusqlite::Error::FromSqlConversionFailure(col, Type::Text, Box::new(err))
}

fn parse_uuid_col(row: &Row<'_>, col: usize) -> rusqlite::Result<Uuid> {
    let raw: String = row.get(col)?;
    Uuid::parse_str(&raw).map_err(|e| col_err(col, e))
}

fn parse_opt_uuid_col(row: &Row<'_>, col: usize) -> rusqlite::Result<Option<Uuid>> {
    let raw: Option<String> = row.get(col)?;
    raw.map(|s| Uuid::parse_str(&s).map_err(|e| col_err(col, e)))
        .transpose()
}

fn parse_ts_col(row: &Row<'_>, col: usize) -> rusqlite::Result<DateTime<Utc>> {
    let raw: String = row.get(col)?;
    parse_ts(&raw).map_err(|e| col_err(col, e))
}

fn parse_opt_ts_col(row: &Row<'_>, col: usize) -> rusqlite::Result<Option<DateTime<Utc>>> {
    let raw: Option<String> = row.get(col)?;
    raw.map(|s| parse_ts(&s).map_err(|e| col_err(col, e)))
        .transpose()
}

fn parse_enum_col<T>(
    row: &Row<'_>,
    col: usize,
    parser: fn(&str) -> Option<T>,
    kind: &str,
) -> rusqlite::Result<T> {
    let raw: String = row.get(col)?;
    parser(&raw)
        .ok_or_else(|| col_err(col, std::io::Error::other(format!("invalid {kind}: {raw}"))))
}

fn parse_json_col<T: DeserializeOwned>(row: &Row<'_>, col: usize) -> rusqlite::Result<T> {
    let raw: String = row.get(col)?;
    serde_json::from_str(&raw).map_err(|e| col_err(col, e))
}

fn parse_opt_json_col<T: DeserializeOwned>(
    row: &Row<'_>,
    col: usize,
) -> rusqlite::Result<Option<T>> {
    let raw: Option<String> = row.get(col)?;
    raw.map(|s| serde_json::from_str(&s).map_err(|e| col_err(col, e)))
        .transpose()
}

fn parse_u32_col(row: &Row<'_>, col: usize) -> rusqlite::Result<u32> {
    let v: i64 = row.get(col)?;
    u32::try_from(v)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(col, Type::Integer, Box::new(e)))
}

fn parse_u64_col(row: &Row<'_>, col: usize) -> rusqlite::Result<u64> {
    let v: i64 = row.get(col)?;
    u64::try_from(v)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(col, Type::Integer, Box::new(e)))
}

pub(super) fn insert_run_tx(conn: &rusqlite::Connection, run: &ScheduleRun) -> Result<()> {
    let ai_json = run
        .ai_diagnosis
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    conn.execute(
        &format!(
            "INSERT INTO schedule_runs ({RUN_COLUMNS})
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)"
        ),
        rusqlite::params![
            run.id.to_string(),
            run.job_id.to_string(),
            run.trigger_kind.as_str(),
            run.status.as_str(),
            i64::from(run.attempt),
            run.runner_id,
            run.lease_expires_at.map(format_ts),
            format_ts(run.started_at),
            run.finished_at.map(format_ts),
            run.duration_ms,
            run.summary,
            ai_json,
            run.error_message,
        ],
    )?;
    Ok(())
}

pub(super) fn row_to_scheduled_job(row: &Row<'_>) -> rusqlite::Result<ScheduledJob> {
    // Column 9 (`action_kind`) is a queryable mirror of `action.kind()`.
    Ok(ScheduledJob {
        id: parse_uuid_col(row, 0)?,
        name: row.get(1)?,
        description: row.get(2)?,
        enabled: row.get(3)?,
        schedule_kind: parse_enum_col(row, 4, ScheduleKind::parse, "schedule_kind")?,
        schedule_expr: row.get(5)?,
        timezone: parse_enum_col(row, 6, ScheduleTimezone::parse, "timezone")?,
        next_run_at: parse_opt_ts_col(row, 7)?,
        last_run_at: parse_opt_ts_col(row, 8)?,
        action: parse_json_col::<JobAction>(row, 10)?,
        target: parse_json_col::<TargetSelector>(row, 11)?,
        allow_prod: row.get(12)?,
        allow_destructive: row.get(13)?,
        concurrency_policy: parse_enum_col(
            row,
            14,
            ConcurrencyPolicy::parse,
            "concurrency_policy",
        )?,
        missed_run_policy: parse_enum_col(row, 15, MissedRunPolicy::parse, "missed_run_policy")?,
        timeout_secs: parse_u64_col(row, 16)?,
        max_retries: parse_u32_col(row, 17)?,
        retry_backoff_secs: parse_u64_col(row, 18)?,
        ai_analysis_mode: parse_enum_col(row, 19, AiAnalysisMode::parse, "ai_analysis_mode")?,
        notify: parse_json_col::<NotifyPolicy>(row, 20)?,
        created_at: parse_ts_col(row, 21)?,
        updated_at: parse_ts_col(row, 22)?,
    })
}

pub(super) fn row_to_schedule_run(row: &Row<'_>) -> rusqlite::Result<ScheduleRun> {
    Ok(ScheduleRun {
        id: parse_uuid_col(row, 0)?,
        job_id: parse_uuid_col(row, 1)?,
        trigger_kind: parse_enum_col(row, 2, TriggerKind::parse, "trigger_kind")?,
        status: parse_enum_col(row, 3, RunStatus::parse, "run_status")?,
        attempt: parse_u32_col(row, 4)?,
        runner_id: row.get(5)?,
        lease_expires_at: parse_opt_ts_col(row, 6)?,
        started_at: parse_ts_col(row, 7)?,
        finished_at: parse_opt_ts_col(row, 8)?,
        duration_ms: row.get(9)?,
        summary: row.get(10)?,
        ai_diagnosis: parse_opt_json_col::<ErrorDiagnosisResult>(row, 11)?,
        error_message: row.get(12)?,
    })
}

pub(super) fn row_to_schedule_run_target(row: &Row<'_>) -> rusqlite::Result<ScheduleRunTarget> {
    Ok(ScheduleRunTarget {
        id: parse_uuid_col(row, 0)?,
        run_id: parse_uuid_col(row, 1)?,
        target_name: row.get(2)?,
        connection_id: parse_opt_uuid_col(row, 3)?,
        status: parse_enum_col(row, 4, TargetRunStatus::parse, "target_run_status")?,
        exit_code: row.get(5)?,
        duration_ms: row.get(6)?,
        stdout_text: row.get(7)?,
        stderr_text: row.get(8)?,
        truncated: row.get(9)?,
    })
}
