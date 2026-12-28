use super::{
    JOB_COLUMNS, RUN_COLUMNS, format_ts, insert_run_tx, parse_ts, row_to_schedule_run,
    row_to_scheduled_job,
};
use crate::database::Database;
use crate::models::{
    ConcurrencyPolicy, LEASE_DURATION_SECS, MAX_RETENTION_DAYS, MAX_RETENTION_RUNS_PER_JOB,
    MissedRunPolicy, OVERDUE_GRACE_SECS, RunStatus, ScheduleKind, ScheduleRun, ScheduledJob,
    TriggerKind,
};
use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use rusqlite::{Connection as SqliteConnection, OptionalExtension, params};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedJobRun {
    pub job: ScheduledJob,
    pub run: ScheduleRun,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClaimCycleOutcome {
    pub reaped_stale: usize,
    pub skipped_missed: usize,
    pub skipped_overlap: usize,
    pub queued: usize,
    pub claimed: Vec<ClaimedJobRun>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManualClaimOutcome {
    Claimed(ScheduleRun),
    Queued(ScheduleRun),
    SkippedOverlap(ScheduleRun),
}

impl Database {
    pub fn claim_due_jobs<F>(
        &self,
        runner_id: &str,
        now_utc: DateTime<Utc>,
        mut next_slot_fn: F,
    ) -> Result<ClaimCycleOutcome>
    where
        F: FnMut(&ScheduledJob, DateTime<Utc>) -> Result<Option<DateTime<Utc>>>,
    {
        self.with_immediate_tx(|| {
            let mut outcome = ClaimCycleOutcome::default();
            outcome.reaped_stale = reap_stale_leases_tx(&self.conn, now_utc)?;
            outcome
                .claimed
                .extend(recover_orphaned_queues_tx(&self.conn, runner_id, now_utc)?);

            let mut due_jobs = select_due_jobs_tx(&self.conn, now_utc)?;
            due_jobs.sort_by(|a, b| a.next_run_at.cmp(&b.next_run_at).then(a.name.cmp(&b.name)));
            for mut job in due_jobs {
                let Some(due_at) = job.next_run_at else {
                    continue;
                };
                let is_overdue = (now_utc - due_at) > Duration::seconds(OVERDUE_GRACE_SECS);
                let trigger_kind = if is_overdue {
                    TriggerKind::WakeCatchup
                } else {
                    TriggerKind::Scheduled
                };
                let (new_enabled, new_next) = if job.schedule_kind == ScheduleKind::Once {
                    (false, None)
                } else {
                    (true, next_slot_fn(&job, now_utc)?)
                };

                if is_overdue && job.missed_run_policy == MissedRunPolicy::Skip {
                    update_job_schedule_tx(
                        &self.conn,
                        job.id,
                        new_enabled,
                        new_next,
                        None,
                        now_utc,
                    )?;
                    outcome.skipped_missed += 1;
                    continue;
                }

                let res = claim_with_policy_tx(
                    &self.conn,
                    &job,
                    trigger_kind,
                    runner_id,
                    now_utc,
                    "superseded by new scheduled run (cancel_previous)",
                )?;
                let last_run = matches!(&res, ManualClaimOutcome::Claimed(_)).then_some(now_utc);
                update_job_schedule_tx(
                    &self.conn,
                    job.id,
                    new_enabled,
                    new_next,
                    last_run,
                    now_utc,
                )?;
                match res {
                    ManualClaimOutcome::SkippedOverlap(_) => outcome.skipped_overlap += 1,
                    ManualClaimOutcome::Queued(_) => outcome.queued += 1,
                    ManualClaimOutcome::Claimed(run) => {
                        job.enabled = new_enabled;
                        job.next_run_at = new_next;
                        job.last_run_at = Some(now_utc);
                        job.updated_at = now_utc;
                        outcome.claimed.push(ClaimedJobRun { job, run });
                    }
                }
            }

            Ok(outcome)
        })
    }

    pub fn claim_manual_run(
        &self,
        job: &ScheduledJob,
        trigger_kind: TriggerKind,
        runner_id: &str,
        now_utc: DateTime<Utc>,
    ) -> Result<ManualClaimOutcome> {
        self.with_immediate_tx(|| {
            if trigger_kind == TriggerKind::DryRun {
                let lease_exp = now_utc + Duration::seconds(LEASE_DURATION_SECS);
                let run = make_run(
                    job.id,
                    trigger_kind,
                    RunStatus::Running,
                    runner_id,
                    now_utc,
                    Some(lease_exp),
                );
                insert_run_tx(&self.conn, &run)?;
                return Ok(ManualClaimOutcome::Claimed(run));
            }
            claim_with_policy_tx(
                &self.conn,
                job,
                trigger_kind,
                runner_id,
                now_utc,
                "superseded by new manual run (cancel_previous)",
            )
        })
    }

    pub fn claim_next_queued_run(
        &self,
        job_id: Uuid,
        runner_id: &str,
        now_utc: DateTime<Utc>,
    ) -> Result<Option<ClaimedJobRun>> {
        self.with_immediate_tx(|| {
            let job_sql = format!("SELECT {JOB_COLUMNS} FROM scheduled_jobs WHERE id = ?1");
            let Some(job) = self
                .conn
                .prepare(&job_sql)?
                .query_row(params![job_id.to_string()], row_to_scheduled_job)
                .optional()?
            else {
                return Ok(None);
            };
            if !active_running_run_ids_tx(&self.conn, job_id, now_utc)?.is_empty() {
                return Ok(None);
            }
            let Some(run) = promote_oldest_queued_tx(&self.conn, job_id, runner_id, now_utc)?
            else {
                return Ok(None);
            };
            Ok(Some(ClaimedJobRun { job, run }))
        })
    }

    pub fn extend_run_lease(
        &self,
        run_id: Uuid,
        runner_id: &str,
        now_utc: DateTime<Utc>,
    ) -> Result<bool> {
        let new_exp = format_ts(now_utc + Duration::seconds(LEASE_DURATION_SECS));
        let rows = self.conn.execute(
            "UPDATE schedule_runs
             SET lease_expires_at = ?3
             WHERE id = ?1 AND runner_id = ?2 AND status = 'running'",
            params![run_id.to_string(), runner_id, new_exp],
        )?;
        Ok(rows > 0)
    }

    pub fn prune_schedule_runs(&self, now_utc: DateTime<Utc>) -> Result<usize> {
        self.with_immediate_tx(|| {
            let cutoff = now_utc - Duration::days(MAX_RETENTION_DAYS);
            let job_ids: Vec<String> = self
                .conn
                .prepare("SELECT DISTINCT job_id FROM schedule_runs")?
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;

            let mut to_delete = Vec::new();
            let mut runs_stmt = self.conn.prepare(
                "SELECT id, status, started_at, rowid FROM schedule_runs WHERE job_id = ?1",
            )?;
            for jid in job_ids {
                let mut terminal: Vec<(String, DateTime<Utc>, i64)> = Vec::new();
                let rows = runs_stmt.query_map(params![jid], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })?;
                for row in rows {
                    let (id, status_str, started_str, rowid): (String, String, String, i64) = row?;
                    if RunStatus::parse(&status_str).is_some_and(|s| !s.is_terminal()) {
                        continue;
                    }
                    terminal.push((id, parse_ts(&started_str)?, rowid));
                }
                terminal.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)));
                for (idx, (id, started_at, _)) in terminal.into_iter().enumerate() {
                    if idx >= MAX_RETENTION_RUNS_PER_JOB || started_at < cutoff {
                        to_delete.push(id);
                    }
                }
            }

            let mut del = self
                .conn
                .prepare("DELETE FROM schedule_runs WHERE id = ?1")?;
            for id in &to_delete {
                del.execute(params![id])?;
            }
            Ok(to_delete.len())
        })
    }
}

fn claim_with_policy_tx(
    conn: &SqliteConnection,
    job: &ScheduledJob,
    trigger_kind: TriggerKind,
    runner_id: &str,
    now_utc: DateTime<Utc>,
    cancel_reason: &str,
) -> Result<ManualClaimOutcome> {
    let active_ids = active_running_run_ids_tx(conn, job.id, now_utc)?;
    if !active_ids.is_empty() {
        match job.concurrency_policy {
            ConcurrencyPolicy::Skip => {
                let run = make_run(
                    job.id,
                    trigger_kind,
                    RunStatus::SkippedOverlap,
                    runner_id,
                    now_utc,
                    None,
                );
                insert_run_tx(conn, &run)?;
                return Ok(ManualClaimOutcome::SkippedOverlap(run));
            }
            ConcurrencyPolicy::Queue => {
                let run = make_run(
                    job.id,
                    trigger_kind,
                    RunStatus::Queued,
                    runner_id,
                    now_utc,
                    None,
                );
                insert_run_tx(conn, &run)?;
                return Ok(ManualClaimOutcome::Queued(run));
            }
            ConcurrencyPolicy::CancelPrevious => {
                cancel_runs_tx(conn, &active_ids, now_utc, cancel_reason)?;
            }
        }
    }
    let lease_exp = now_utc + Duration::seconds(LEASE_DURATION_SECS);
    let run = make_run(
        job.id,
        trigger_kind,
        RunStatus::Running,
        runner_id,
        now_utc,
        Some(lease_exp),
    );
    insert_run_tx(conn, &run)?;
    Ok(ManualClaimOutcome::Claimed(run))
}

fn reap_stale_leases_tx(conn: &SqliteConnection, now_utc: DateTime<Utc>) -> Result<usize> {
    let mut stmt = conn.prepare(
        "SELECT id, started_at, lease_expires_at FROM schedule_runs
         WHERE status = 'running' AND lease_expires_at IS NOT NULL",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    let mut stale = Vec::new();
    for row in rows {
        let (id, started_str, exp_str): (String, String, String) = row?;
        if parse_ts(&exp_str)? < now_utc {
            let dur = (now_utc - parse_ts(&started_str)?)
                .num_milliseconds()
                .max(0);
            stale.push((id, dur));
        }
    }
    let now_str = format_ts(now_utc);
    let mut upd = conn.prepare(
        "UPDATE schedule_runs
         SET status = 'failed', lease_expires_at = NULL, finished_at = ?2, duration_ms = ?3,
             error_message = 'runner lease expired (process terminated or system suspended)'
         WHERE id = ?1",
    )?;
    for (id, dur) in &stale {
        upd.execute(params![id, now_str, dur])?;
    }
    Ok(stale.len())
}

fn recover_orphaned_queues_tx(
    conn: &SqliteConnection,
    runner_id: &str,
    now_utc: DateTime<Utc>,
) -> Result<Vec<ClaimedJobRun>> {
    let sql =
        format!("SELECT {JOB_COLUMNS} FROM scheduled_jobs WHERE enabled = 1 ORDER BY name ASC");
    let jobs: Vec<ScheduledJob> = conn
        .prepare(&sql)?
        .query_map([], row_to_scheduled_job)?
        .collect::<rusqlite::Result<_>>()?;
    let mut recovered = Vec::new();
    for job in jobs {
        if !active_running_run_ids_tx(conn, job.id, now_utc)?.is_empty() {
            continue;
        }
        if let Some(run) = promote_oldest_queued_tx(conn, job.id, runner_id, now_utc)? {
            recovered.push(ClaimedJobRun { job, run });
        }
    }
    Ok(recovered)
}

fn promote_oldest_queued_tx(
    conn: &SqliteConnection,
    job_id: Uuid,
    runner_id: &str,
    now_utc: DateTime<Utc>,
) -> Result<Option<ScheduleRun>> {
    let sql = format!(
        "SELECT {RUN_COLUMNS} FROM schedule_runs
         WHERE job_id = ?1 AND status = 'queued' ORDER BY started_at ASC, rowid ASC LIMIT 1"
    );
    let Some(mut run) = conn
        .prepare(&sql)?
        .query_row(params![job_id.to_string()], row_to_schedule_run)
        .optional()?
    else {
        return Ok(None);
    };
    let lease_exp = now_utc + Duration::seconds(LEASE_DURATION_SECS);
    conn.execute(
        "UPDATE schedule_runs SET status = 'running', runner_id = ?2, lease_expires_at = ?3, started_at = ?4 WHERE id = ?1",
        params![run.id.to_string(), runner_id, format_ts(lease_exp), format_ts(now_utc)],
    )?;
    run.status = RunStatus::Running;
    run.runner_id = runner_id.to_string();
    run.lease_expires_at = Some(lease_exp);
    run.started_at = now_utc;
    Ok(Some(run))
}

fn select_due_jobs_tx(
    conn: &SqliteConnection,
    now_utc: DateTime<Utc>,
) -> Result<Vec<ScheduledJob>> {
    let sql = format!(
        "SELECT {JOB_COLUMNS} FROM scheduled_jobs WHERE enabled = 1 AND next_run_at IS NOT NULL"
    );
    let jobs: Vec<ScheduledJob> = conn
        .prepare(&sql)?
        .query_map([], row_to_scheduled_job)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(jobs
        .into_iter()
        .filter(|j| j.next_run_at.is_some_and(|ts| ts <= now_utc))
        .collect())
}

fn active_running_run_ids_tx(
    conn: &SqliteConnection,
    job_id: Uuid,
    now_utc: DateTime<Utc>,
) -> Result<Vec<(String, DateTime<Utc>)>> {
    let mut stmt = conn.prepare(
        "SELECT id, started_at, lease_expires_at FROM schedule_runs WHERE job_id = ?1 AND status = 'running'",
    )?;
    let rows = stmt.query_map(params![job_id.to_string()], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
    })?;
    let mut active = Vec::new();
    for row in rows {
        let (id, started_str, exp_opt): (String, String, Option<String>) = row?;
        if exp_opt.map_or(Ok(true), |s| parse_ts(&s).map(|exp| exp >= now_utc))? {
            active.push((id, parse_ts(&started_str)?));
        }
    }
    Ok(active)
}

fn cancel_runs_tx(
    conn: &SqliteConnection,
    runs: &[(String, DateTime<Utc>)],
    now_utc: DateTime<Utc>,
    reason: &str,
) -> Result<()> {
    let now_str = format_ts(now_utc);
    let mut stmt = conn.prepare(
        "UPDATE schedule_runs
         SET status = 'cancelled', lease_expires_at = NULL, finished_at = ?2, duration_ms = ?3, error_message = ?4
         WHERE id = ?1",
    )?;
    for (id, started_at) in runs {
        let dur = (now_utc - *started_at).num_milliseconds().max(0);
        stmt.execute(params![id, now_str, dur, reason])?;
    }
    Ok(())
}

fn update_job_schedule_tx(
    conn: &SqliteConnection,
    job_id: Uuid,
    enabled: bool,
    next_run_at: Option<DateTime<Utc>>,
    last_run_at: Option<DateTime<Utc>>,
    now_utc: DateTime<Utc>,
) -> Result<()> {
    let now_str = format_ts(now_utc);
    conn.execute(
        "UPDATE scheduled_jobs
         SET enabled = ?2, next_run_at = ?3, last_run_at = COALESCE(?4, last_run_at), updated_at = ?5
         WHERE id = ?1",
        params![
            job_id.to_string(),
            enabled,
            next_run_at.map(format_ts),
            last_run_at.map(format_ts),
            now_str,
        ],
    )?;
    Ok(())
}

fn make_run(
    job_id: Uuid,
    trigger_kind: TriggerKind,
    status: RunStatus,
    runner_id: &str,
    started_at: DateTime<Utc>,
    lease_expires_at: Option<DateTime<Utc>>,
) -> ScheduleRun {
    let is_skip = status == RunStatus::SkippedOverlap;
    ScheduleRun {
        id: Uuid::new_v4(),
        job_id,
        trigger_kind,
        status,
        attempt: 1,
        runner_id: runner_id.to_string(),
        lease_expires_at,
        started_at,
        finished_at: is_skip.then_some(started_at),
        duration_ms: is_skip.then_some(0),
        summary: if is_skip {
            "skipped due to active overlapping run".into()
        } else {
            String::new()
        },
        ai_diagnosis: None,
        error_message: None,
    }
}
