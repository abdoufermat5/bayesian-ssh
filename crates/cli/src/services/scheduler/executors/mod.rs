//! Action executors for scheduled jobs with timeout, retry, cancellation, and dry-run support.

mod health;
mod ops;
mod ssh;
#[cfg(test)]
mod tests;

use std::time::{Duration, Instant};

use tokio::sync::watch;
use uuid::Uuid;

use crate::config::AppConfig;
use crate::database::Database;
use crate::models::{
    JobAction, MAX_TARGET_OUTPUT_BYTES, RunStatus, ScheduleRunTarget, ScheduledJob,
    TargetRunStatus, cap_and_strip_output,
};

#[derive(Debug, Clone)]
pub struct ExecutionOutcome {
    pub status: RunStatus,
    pub summary: String,
    pub error_message: Option<String>,
    pub targets: Vec<ScheduleRunTarget>,
}

pub async fn execute_job_run(
    db: &Database,
    config: &AppConfig,
    job: &ScheduledJob,
    run_id: Uuid,
    dry_run: bool,
    cancel_rx: watch::Receiver<bool>,
) -> ExecutionOutcome {
    if *cancel_rx.borrow() {
        return cancelled_outcome(Vec::new());
    }

    let max_attempts = if dry_run {
        1
    } else {
        job.max_retries.saturating_add(1)
    };
    let timeout = Duration::from_secs(job.timeout_secs.max(1));

    for attempt in 1..=max_attempts {
        if *cancel_rx.borrow() {
            return cancelled_outcome(Vec::new());
        }
        let mut cancel_watch = cancel_rx.clone();
        let outcome = tokio::select! {
            biased;
            () = wait_for_cancel(&mut cancel_watch) => cancelled_outcome(Vec::new()),
            () = tokio::time::sleep(timeout) => ExecutionOutcome {
                status: RunStatus::TimedOut,
                summary: format!("job timed out after {}s", job.timeout_secs),
                error_message: Some(format!("job timed out after {}s", job.timeout_secs)),
                targets: Vec::new(),
            },
            res = execute_attempt(db, config, job, run_id, dry_run) => res,
        };

        let retryable = matches!(
            outcome.status,
            RunStatus::Failed | RunStatus::PartialFailure | RunStatus::TimedOut
        );
        if !dry_run && attempt < max_attempts && retryable {
            let backoff = Duration::from_secs(job.retry_backoff_secs);
            if !backoff.is_zero() {
                let mut sleep_cancel = cancel_rx.clone();
                tokio::select! {
                    biased;
                    () = wait_for_cancel(&mut sleep_cancel) => {
                        return cancelled_outcome(outcome.targets);
                    }
                    () = tokio::time::sleep(backoff) => {}
                }
            }
            continue;
        }
        return outcome;
    }

    cancelled_outcome(Vec::new())
}

async fn execute_attempt(
    db: &Database,
    config: &AppConfig,
    job: &ScheduledJob,
    run_id: Uuid,
    dry_run: bool,
) -> ExecutionOutcome {
    match &job.action {
        JobAction::Snippet { snippet_id, params } => {
            ssh::execute_snippet(db, config, job, run_id, dry_run, *snippet_id, params).await
        }
        JobAction::Command { command, shell } => {
            ssh::execute_command(db, config, job, run_id, dry_run, command, shell.as_deref()).await
        }
        JobAction::InventorySync { source_ids } => {
            ops::execute_inventory_sync(db, config, run_id, dry_run, source_ids).await
        }
        JobAction::PqcAudit {
            fail_on_classical,
            include_local_audit,
        } => {
            ssh::execute_pqc_audit(
                db,
                config,
                job,
                run_id,
                dry_run,
                *fail_on_classical,
                *include_local_audit,
            )
            .await
        }
        JobAction::VaultBackup {
            output_dir,
            keep_last,
            encrypt_export,
        } => ops::execute_vault_backup(
            db,
            config,
            job.id,
            run_id,
            dry_run,
            ops::VaultBackupOpts {
                output_dir: output_dir.as_deref(),
                keep_last: *keep_last,
                encrypt_export: *encrypt_export,
            },
        ),
        JobAction::TunnelHealth {
            tunnel_ids,
            auto_restart,
        } => {
            health::execute_tunnel_health(
                db,
                config,
                job,
                run_id,
                dry_run,
                tunnel_ids,
                *auto_restart,
            )
            .await
        }
        JobAction::AiSummary {
            lookback_hours,
            include_pqc,
            include_failed_runs,
            use_llm,
        } => {
            health::execute_ai_summary(
                db,
                config,
                run_id,
                dry_run,
                health::AiSummaryOpts {
                    lookback_hours: *lookback_hours,
                    include_pqc: *include_pqc,
                    include_failed_runs: *include_failed_runs,
                    use_llm: *use_llm,
                },
            )
            .await
        }
    }
}

async fn wait_for_cancel(cancel_rx: &mut watch::Receiver<bool>) {
    while !*cancel_rx.borrow() {
        if cancel_rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

pub(super) fn ok_outcome(summary: String, targets: Vec<ScheduleRunTarget>) -> ExecutionOutcome {
    ExecutionOutcome {
        status: RunStatus::Succeeded,
        summary,
        error_message: None,
        targets,
    }
}

pub(super) fn blocked_outcome(reason: String, targets: Vec<ScheduleRunTarget>) -> ExecutionOutcome {
    ExecutionOutcome {
        status: RunStatus::BlockedGuardrail,
        summary: reason.clone(),
        error_message: Some(reason),
        targets,
    }
}

pub(super) fn cancelled_outcome(targets: Vec<ScheduleRunTarget>) -> ExecutionOutcome {
    ExecutionOutcome {
        status: RunStatus::Cancelled,
        summary: "run cancelled".to_string(),
        error_message: Some("run cancelled".to_string()),
        targets,
    }
}

pub(super) fn failed_outcome(msg: String) -> ExecutionOutcome {
    ExecutionOutcome {
        status: RunStatus::Failed,
        summary: msg.clone(),
        error_message: Some(msg),
        targets: Vec::new(),
    }
}

pub(super) fn empty_allowed_outcome(blocked: Vec<ScheduleRunTarget>) -> ExecutionOutcome {
    if blocked.is_empty() {
        return failed_outcome("no eligible targets matched selector".to_string());
    }
    summarize_targets(blocked, "guardrail check")
}

pub(super) fn summarize_targets(targets: Vec<ScheduleRunTarget>, label: &str) -> ExecutionOutcome {
    let mut ok = 0usize;
    let mut timed_out = 0usize;
    let mut blocked = 0usize;
    let mut failed = 0usize;
    let mut first_err: Option<String> = None;

    for t in &targets {
        match t.status {
            TargetRunStatus::Succeeded | TargetRunStatus::DryRun => ok += 1,
            TargetRunStatus::TimedOut => {
                timed_out += 1;
                if first_err.is_none() && !t.stderr_text.is_empty() {
                    first_err = Some(t.stderr_text.clone());
                }
            }
            TargetRunStatus::PendingChangeBlocked | TargetRunStatus::ProdBlocked => {
                blocked += 1;
                if first_err.is_none() && !t.stderr_text.is_empty() {
                    first_err = Some(t.stderr_text.clone());
                }
            }
            TargetRunStatus::Failed | TargetRunStatus::AuthRequired => {
                failed += 1;
                if first_err.is_none() && !t.stderr_text.is_empty() {
                    first_err = Some(t.stderr_text.clone());
                }
            }
        }
    }

    let status = if targets.is_empty() {
        RunStatus::Failed
    } else if ok > 0 && (failed + timed_out + blocked) > 0 {
        RunStatus::PartialFailure
    } else if ok > 0 {
        RunStatus::Succeeded
    } else if blocked > 0 && failed == 0 && timed_out == 0 {
        RunStatus::BlockedGuardrail
    } else if timed_out > 0 && failed == 0 && blocked == 0 {
        RunStatus::TimedOut
    } else {
        RunStatus::Failed
    };

    let summary = format!(
        "{label}: {ok} succeeded, {failed} failed, {timed_out} timed out, {blocked} blocked"
    );
    let error_message = status.is_failure().then(|| {
        first_err
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| summary.clone())
    });

    ExecutionOutcome {
        status,
        summary,
        error_message,
        targets,
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct TargetMeta {
    pub connection_id: Option<Uuid>,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<i64>,
}

impl TargetMeta {
    pub const fn conn(connection_id: Uuid) -> Self {
        Self {
            connection_id: Some(connection_id),
            exit_code: None,
            duration_ms: None,
        }
    }

    pub const fn timed(duration_ms: i64, exit_code: Option<i32>) -> Self {
        Self {
            connection_id: None,
            exit_code,
            duration_ms: Some(duration_ms),
        }
    }
}

pub(super) fn make_target(
    run_id: Uuid,
    target_name: &str,
    status: TargetRunStatus,
    meta: TargetMeta,
    stdout_raw: &str,
    stderr_raw: &str,
) -> ScheduleRunTarget {
    let (stdout_text, out_trunc) =
        cap_and_strip_output(stdout_raw.as_bytes(), MAX_TARGET_OUTPUT_BYTES);
    let (stderr_text, err_trunc) =
        cap_and_strip_output(stderr_raw.as_bytes(), MAX_TARGET_OUTPUT_BYTES);
    ScheduleRunTarget {
        id: Uuid::new_v4(),
        run_id,
        target_name: target_name.to_string(),
        connection_id: meta.connection_id,
        status,
        exit_code: meta.exit_code,
        duration_ms: meta.duration_ms,
        stdout_text,
        stderr_text,
        truncated: out_trunc || err_trunc,
    }
}

pub(super) fn elapsed_ms(started: Instant) -> i64 {
    i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX)
}
