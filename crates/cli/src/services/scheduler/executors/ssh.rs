//! SSH-targeted scheduled job executors (`Snippet`, `Command`, `PqcAudit`).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use uuid::Uuid;

use super::{
    ExecutionOutcome, TargetMeta, blocked_outcome, elapsed_ms, empty_allowed_outcome,
    failed_outcome, make_target, ok_outcome, summarize_targets,
};
use crate::cli::utils::MAX_PARALLEL_HOSTS;
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::{Connection, ScheduledJob, Snippet, TargetRunStatus};
use crate::services::exec::{BatchExecOptions, BatchExecOutcome, run_on_targets};
use crate::services::pqc::{PqcProbeResult, probe_host_kex, summarize_fleet};
use crate::services::scheduler::guardrails::{evaluate_job_guardrails, resolve_targets};
use crate::services::security::build_audit_report;
use crate::services::snippet::{render_snippet, shell_quote};

pub(super) async fn execute_snippet(
    db: &Database,
    config: &AppConfig,
    job: &ScheduledJob,
    run_id: Uuid,
    dry_run: bool,
    snippet_id: Uuid,
    params: &HashMap<String, String>,
) -> ExecutionOutcome {
    let snippet = match db.snippet(&snippet_id.to_string()) {
        Ok(Some(s)) => s,
        Ok(None) => return failed_outcome(format!("snippet {snippet_id} not found")),
        Err(e) => return failed_outcome(format!("failed to load snippet: {e:#}")),
    };
    let rendered = match render_snippet(&snippet, params) {
        Ok(r) => r,
        Err(e) => {
            return failed_outcome(format!(
                "failed to render snippet '{}': {e:#}",
                snippet.name
            ));
        }
    };
    let outcome = run_ssh_command(
        db,
        config,
        job,
        run_id,
        dry_run,
        &rendered.command,
        Some(&snippet),
    )
    .await;
    if !dry_run
        && outcome.targets.iter().any(|t| {
            matches!(
                t.status,
                TargetRunStatus::Succeeded
                    | TargetRunStatus::Failed
                    | TargetRunStatus::TimedOut
                    | TargetRunStatus::AuthRequired
            )
        })
    {
        let _ = db.record_snippet_usage(&snippet.id.to_string());
    }
    outcome
}

pub(super) async fn execute_command(
    db: &Database,
    config: &AppConfig,
    job: &ScheduledJob,
    run_id: Uuid,
    dry_run: bool,
    command: &str,
    shell: Option<&str>,
) -> ExecutionOutcome {
    if command.trim().is_empty() {
        return failed_outcome("command must not be empty".to_string());
    }
    let effective = match shell.map(str::trim).filter(|s| !s.is_empty()) {
        Some(sh) => format!("{} -c {}", shell_quote(sh), shell_quote(command)),
        None => command.to_string(),
    };
    run_ssh_command(db, config, job, run_id, dry_run, &effective, None).await
}

async fn run_ssh_command(
    db: &Database,
    config: &AppConfig,
    job: &ScheduledJob,
    run_id: Uuid,
    dry_run: bool,
    command: &str,
    snippet: Option<&Snippet>,
) -> ExecutionOutcome {
    let resolved = match resolve_targets(db, &job.target, run_id, true) {
        Ok(r) => r,
        Err(e) => return failed_outcome(format!("target resolution failed: {e:#}")),
    };
    let eval = evaluate_job_guardrails(job, run_id, &resolved, snippet, &config.environment);
    if let Some(reason) = eval.job_blocked_reason {
        return blocked_outcome(reason, eval.blocked_targets);
    }
    if eval.allowed_connections.is_empty() {
        return empty_allowed_outcome(eval.blocked_targets);
    }
    if dry_run {
        let ok_n = eval.allowed_connections.len();
        let blk_n = eval.blocked_targets.len();
        let mut targets = eval.blocked_targets;
        for c in &eval.allowed_connections {
            targets.push(make_target(
                run_id,
                &c.name,
                TargetRunStatus::DryRun,
                TargetMeta::conn(c.id),
                command,
                "",
            ));
        }
        return ok_outcome(
            format!("dry-run: {ok_n} target(s) would run ({blk_n} blocked)"),
            targets,
        );
    }

    let opts = BatchExecOptions {
        timeout: Some(Duration::from_secs(job.timeout_secs.max(1))),
        ..BatchExecOptions::default()
    };
    let results = run_on_targets(&eval.allowed_connections, command, opts, config).await;
    let mut targets = eval.blocked_targets;
    for res in results {
        let status = match res.outcome {
            BatchExecOutcome::Succeeded => TargetRunStatus::Succeeded,
            BatchExecOutcome::Failed | BatchExecOutcome::TransportError => TargetRunStatus::Failed,
            BatchExecOutcome::TimedOut => TargetRunStatus::TimedOut,
            BatchExecOutcome::AuthRequired => TargetRunStatus::AuthRequired,
        };
        let stderr = if res.stderr_text.is_empty() {
            res.error_message.unwrap_or_default()
        } else {
            res.stderr_text
        };
        targets.push(make_target(
            run_id,
            &res.target_name,
            status,
            TargetMeta {
                connection_id: Some(res.connection_id),
                exit_code: res.exit_code,
                duration_ms: Some(res.duration_ms),
            },
            &res.stdout_text,
            &stderr,
        ));
    }
    summarize_targets(targets, "ssh exec")
}

pub(super) async fn execute_pqc_audit(
    db: &Database,
    config: &AppConfig,
    job: &ScheduledJob,
    run_id: Uuid,
    dry_run: bool,
    fail_on_classical: bool,
    include_local_audit: bool,
) -> ExecutionOutcome {
    let resolved = match resolve_targets(db, &job.target, run_id, true) {
        Ok(r) => r,
        Err(e) => return failed_outcome(format!("target resolution failed: {e:#}")),
    };
    let eval = evaluate_job_guardrails(job, run_id, &resolved, None, &config.environment);
    if let Some(reason) = eval.job_blocked_reason {
        return blocked_outcome(reason, eval.blocked_targets);
    }
    if dry_run {
        let mut targets = eval.blocked_targets;
        for c in &eval.allowed_connections {
            targets.push(make_target(
                run_id,
                &c.name,
                TargetRunStatus::DryRun,
                TargetMeta::conn(c.id),
                &format!("would probe {}:{}", c.host, c.port),
                "",
            ));
        }
        if include_local_audit {
            targets.push(make_target(
                run_id,
                "local-security-audit",
                TargetRunStatus::DryRun,
                TargetMeta::default(),
                "would run local security audit",
                "",
            ));
        }
        return ok_outcome(format!("dry-run: {} PQC target(s)", targets.len()), targets);
    }
    if eval.allowed_connections.is_empty() && !include_local_audit {
        return empty_allowed_outcome(eval.blocked_targets);
    }

    let probe_timeout = Duration::from_secs(job.timeout_secs.clamp(1, 15));
    let sem = Arc::new(Semaphore::new(MAX_PARALLEL_HOSTS));
    let mut set: JoinSet<(usize, Connection, i64, PqcProbeResult)> = JoinSet::new();
    for (idx, conn) in eval.allowed_connections.iter().cloned().enumerate() {
        let sem = Arc::clone(&sem);
        set.spawn(async move {
            let _permit = sem.acquire_owned().await.ok();
            let started = Instant::now();
            let res = probe_host_kex(&conn.host, conn.port, probe_timeout).await;
            (idx, conn, elapsed_ms(started), res)
        });
    }

    let mut slots: Vec<Option<(Connection, i64, PqcProbeResult)>> =
        vec![None; eval.allowed_connections.len()];
    while let Some(Ok((idx, conn, ms, res))) = set.join_next().await {
        if let Some(slot) = slots.get_mut(idx) {
            *slot = Some((conn, ms, res));
        }
    }

    let probes: Vec<PqcProbeResult> = slots.iter().flatten().map(|(_, _, r)| r.clone()).collect();
    let fleet = summarize_fleet(&probes);
    let mut targets = eval.blocked_targets;

    for (conn, ms, probe) in slots.into_iter().flatten() {
        let offered = probe.offered_kex.join(", ");
        if !probe.reachable {
            let msg = probe.error.unwrap_or_else(|| "unreachable".to_string());
            targets.push(make_target(
                run_id,
                &conn.name,
                TargetRunStatus::Failed,
                TargetMeta {
                    connection_id: Some(conn.id),
                    exit_code: None,
                    duration_ms: Some(ms),
                },
                "",
                &msg,
            ));
        } else if probe.best_kex.is_post_quantum() {
            targets.push(make_target(
                run_id,
                &conn.name,
                TargetRunStatus::Succeeded,
                TargetMeta {
                    connection_id: Some(conn.id),
                    exit_code: Some(0),
                    duration_ms: Some(ms),
                },
                &format!("PQ KEX: {:?} (offered: {offered})", probe.best_kex),
                "",
            ));
        } else if fail_on_classical {
            targets.push(make_target(
                run_id,
                &conn.name,
                TargetRunStatus::Failed,
                TargetMeta {
                    connection_id: Some(conn.id),
                    exit_code: Some(1),
                    duration_ms: Some(ms),
                },
                "",
                &format!(
                    "classical KEX only: {:?} (offered: {offered})",
                    probe.best_kex
                ),
            ));
        } else {
            targets.push(make_target(
                run_id,
                &conn.name,
                TargetRunStatus::Succeeded,
                TargetMeta {
                    connection_id: Some(conn.id),
                    exit_code: Some(0),
                    duration_ms: Some(ms),
                },
                &format!("classical KEX: {:?} (offered: {offered})", probe.best_kex),
                "",
            ));
        }
    }

    if include_local_audit {
        let conns = db.list_connections(None, false).unwrap_or_default();
        let audit = build_audit_report(config, &conns);
        let msg = format!(
            "score={} grade={} critical={} warning={} info={}",
            audit.score, audit.grade, audit.total_critical, audit.total_warning, audit.total_info
        );
        targets.push(make_target(
            run_id,
            "local-security-audit",
            TargetRunStatus::Succeeded,
            TargetMeta {
                connection_id: None,
                exit_code: Some(0),
                duration_ms: None,
            },
            &msg,
            "",
        ));
    }

    let mut outcome = summarize_targets(targets, "pqc audit");
    outcome.summary = format!(
        "PQC audit: pq={} classical={} unreachable={} ({:.0}% ready)",
        fleet.pq_count, fleet.classical_count, fleet.unreachable_count, fleet.readiness_percent
    );
    if fail_on_classical && fleet.classical_count > 0 && outcome.error_message.is_none() {
        outcome.error_message = Some(format!(
            "{} host(s) lack post-quantum KEX",
            fleet.classical_count
        ));
    }
    outcome
}
