//! Post-mortem run diagnosis and fleet health summary synthesis for scheduled jobs.

use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use std::collections::HashMap;
use tracing::warn;
use uuid::Uuid;

use crate::config::AppConfig;
use crate::database::Database;
use crate::models::{
    ActionKind, AiAnalysisMode, JobAction, RunStatus, ScheduleRun, ScheduleRunTarget, ScheduledJob,
    TargetRunStatus, is_prod_connection,
};
use crate::services::ai::synthesis::{
    ErrorDiagnosisRequest, ErrorDiagnosisResult, complete_prompt, diagnose_command_error,
    diagnose_offline_heuristics, redact_for_llm,
};
use crate::services::security::build_audit_report;

#[cfg(test)]
mod tests;

const MAX_CONTEXT_BYTES: usize = 16 * 1024;
const MAX_TARGET_EXCERPT_BYTES: usize = 2048;
const MAX_FAILED_RUNS_IN_SUMMARY: usize = 10;
const RUN_FETCH_LIMIT: usize = 500;

const FLEET_SUMMARY_SYSTEM_PROMPT: &str = "You are a concise Linux and SSH infrastructure SRE \
    assistant. Summarize fleet health, recurring scheduled job failures, and security/PQC \
    posture in 3-6 concise bullet points based strictly on the provided redacted telemetry. \
    Never invent credentials or repeat redacted placeholders.";

/// Analyze a completed or failed scheduled job run using offline heuristics and,
/// when configured and the run failed, an LLM backend.
pub async fn analyze_run_post_mortem(
    job: &ScheduledJob,
    run: &ScheduleRun,
    targets: &[ScheduleRunTarget],
    config: &AppConfig,
    vault_secrets: &[String],
) -> Option<ErrorDiagnosisResult> {
    match job.ai_analysis_mode {
        AiAnalysisMode::Off => return None,
        AiAnalysisMode::OnFailure if !run.status.is_failure() => return None,
        AiAnalysisMode::OnFailure | AiAnalysisMode::Always => {}
    }

    let (raw_context, exit_code) = build_post_mortem_context(job, run, targets);
    let redacted_ctx = redact_for_llm(&raw_context, vault_secrets);
    let redacted_cmd = redact_for_llm(&describe_job_action(&job.action), vault_secrets);
    let pre_redactions = redacted_ctx.total_redactions() + redacted_cmd.total_redactions();

    let req = ErrorDiagnosisRequest {
        command: redacted_cmd.text,
        exit_code,
        cwd: None,
        host_os: Some(std::env::consts::OS.to_string()),
        host_kind: Some(format!("scheduler:{}", job.action.kind().as_str())),
        output_tail: slice_utf8(&redacted_ctx.text, MAX_CONTEXT_BYTES, true).to_string(),
    };

    let mut offline = diagnose_offline_heuristics(&req, vault_secrets);
    offline.redactions_applied = offline.redactions_applied.saturating_add(pre_redactions);

    if run.status.is_failure()
        && let Some(backend) = config.ai.llm_backend.as_ref()
    {
        match diagnose_command_error(Some(backend), &req, vault_secrets).await {
            Ok(mut enriched) => {
                enriched.redactions_applied =
                    enriched.redactions_applied.saturating_add(pre_redactions);
                return Some(enriched);
            }
            Err(err) => warn!(
                job_id = %job.id, run_id = %run.id, error = %err,
                "LLM post-mortem diagnosis failed; falling back to offline heuristics"
            ),
        }
    }
    Some(offline)
}

/// Generate a fleet health summary over the trailing `lookback_hours` window,
/// with optional offline failure diagnosis and LLM synthesis.
pub async fn generate_ai_summary(
    db: &Database,
    config: &AppConfig,
    lookback_hours: u32,
    include_pqc: bool,
    include_failed_runs: bool,
    use_llm: bool,
) -> Result<(String, Option<ErrorDiagnosisResult>)> {
    let cutoff = Utc::now() - Duration::hours(i64::from(lookback_hours));
    let jobs = db.list_scheduled_jobs()?;
    let job_names: HashMap<Uuid, &str> = jobs.iter().map(|j| (j.id, j.name.as_str())).collect();
    let enabled = jobs.iter().filter(|j| j.enabled).count();
    let recent: Vec<ScheduleRun> = db
        .list_schedule_runs(None, RUN_FETCH_LIMIT)?
        .into_iter()
        .filter(|r| r.started_at >= cutoff)
        .collect();

    let (mut ok_cnt, mut fail_cnt, mut active_cnt) = (0usize, 0usize, 0usize);
    for r in &recent {
        if r.status == RunStatus::Succeeded {
            ok_cnt += 1;
        } else if r.status.is_failure() {
            fail_cnt += 1;
        } else if !r.status.is_terminal() {
            active_cnt += 1;
        }
    }
    let other_cnt = recent.len() - ok_cnt - fail_cnt - active_cnt;

    let mut out = format!(
        "Fleet Scheduler Summary (last {lookback_hours}h, env={})\n\
         Jobs: {} total ({enabled} enabled, {} disabled)\n\
         Runs ({} total): {ok_cnt} succeeded, {fail_cnt} failed/blocked, {active_cnt} active, {other_cnt} skipped/cancelled\n",
        config.environment,
        jobs.len(),
        jobs.len().saturating_sub(enabled),
        recent.len(),
    );

    let mut fail_ctx = String::new();
    let mut first_code = 1i32;
    let mut pre_redactions = 0usize;
    if include_failed_runs {
        let failed: Vec<&ScheduleRun> = recent
            .iter()
            .filter(|r| r.status.is_failure())
            .take(MAX_FAILED_RUNS_IN_SUMMARY)
            .collect();
        if failed.is_empty() {
            out.push_str("Failed runs: none in lookback window.\n");
        } else {
            out.push_str(&format!(
                "Recent failed runs (showing {} of {fail_cnt}):\n",
                failed.len()
            ));
            for run in failed {
                let name = job_names.get(&run.job_id).copied().unwrap_or("unknown");
                let targets = db.list_schedule_run_targets(run.id)?;
                let line = format_failed_run_excerpt(name, run, &targets, &mut first_code);
                let redacted = redact_for_llm(&line, &[]);
                pre_redactions = pre_redactions.saturating_add(redacted.total_redactions());
                out.push_str(&redacted.text);
                push_bounded(&mut fail_ctx, &redacted.text, MAX_CONTEXT_BYTES);
            }
        }
    }

    if include_pqc {
        let pqc = collect_pqc_and_host_section(db, config, &jobs, &recent, cutoff)?;
        let redacted_pqc = redact_for_llm(&pqc, &[]);
        pre_redactions = pre_redactions.saturating_add(redacted_pqc.total_redactions());
        out.push_str(&redacted_pqc.text);
    }

    let redacted_summary = redact_for_llm(&out, &[]);
    pre_redactions = pre_redactions.saturating_add(redacted_summary.total_redactions());
    let mut summary = redacted_summary.text;

    let diagnosis = if include_failed_runs && !fail_ctx.is_empty() {
        let redacted_ctx = redact_for_llm(&fail_ctx, &[]);
        let ctx_redactions = redacted_ctx.total_redactions();
        let req = ErrorDiagnosisRequest {
            command: "fleet_scheduler_summary".to_string(),
            exit_code: first_code,
            cwd: None,
            host_os: Some(std::env::consts::OS.to_string()),
            host_kind: Some("scheduler:fleet".to_string()),
            output_tail: slice_utf8(&redacted_ctx.text, MAX_CONTEXT_BYTES, true).to_string(),
        };
        let mut diag = diagnose_offline_heuristics(&req, &[]);
        diag.redactions_applied = diag
            .redactions_applied
            .saturating_add(pre_redactions)
            .saturating_add(ctx_redactions);
        Some(diag)
    } else {
        None
    };

    if use_llm && let Some(backend) = config.ai.llm_backend.as_ref() {
        let redacted_in = redact_for_llm(slice_utf8(&summary, MAX_CONTEXT_BYTES, false), &[]);
        match complete_prompt(backend, FLEET_SUMMARY_SYSTEM_PROMPT, &redacted_in.text).await {
            Ok(reply) if !reply.trim().is_empty() => {
                let clean = redact_for_llm(reply.trim(), &[]).text;
                summary.push_str(&format!("\nAI Fleet Assessment:\n{clean}\n"));
            }
            Ok(_) => warn!("LLM fleet summary returned empty text; retaining offline summary"),
            Err(err) => warn!(error = %err, "LLM fleet summary failed; retaining offline summary"),
        }
    }

    Ok((summary, diagnosis))
}

fn collect_pqc_and_host_section(
    db: &Database,
    config: &AppConfig,
    jobs: &[ScheduledJob],
    recent_runs: &[ScheduleRun],
    cutoff: DateTime<Utc>,
) -> Result<String> {
    let conns = db.list_connections(None, false)?;
    let ssh = conns.iter().filter(|c| c.has_ssh_host()).count();
    let prod = conns
        .iter()
        .filter(|c| is_prod_connection(c, &config.environment))
        .count();
    let stale = conns.iter().filter(|c| c.stale_since.is_some()).count();
    let pending = conns.iter().filter(|c| c.pending_change.is_some()).count();
    let audit = build_audit_report(config, &conns);

    let pqc_ids: Vec<Uuid> = jobs
        .iter()
        .filter(|j| j.action.kind() == ActionKind::PqcAudit)
        .map(|j| j.id)
        .collect();
    let pqc_run = recent_runs
        .iter()
        .find(|r| pqc_ids.contains(&r.job_id))
        .cloned()
        .or_else(|| {
            db.latest_runs_by_job()
                .ok()
                .and_then(|m| pqc_ids.iter().find_map(|id| m.get(id).cloned()))
        });

    let pqc_line = match pqc_run {
        Some(r) => format!(
            "  Latest PQC Audit Run (since {}, started {}): status={} summary={}\n",
            cutoff.to_rfc3339(),
            r.started_at.to_rfc3339(),
            r.status.as_str(),
            slice_utf8(&r.summary, 256, false)
        ),
        None => "  PQC Audit Runs: none recorded yet.\n".to_string(),
    };

    Ok(format!(
        "Host & Security Posture:\n  \
         Connections: {} total ({ssh} SSH, {prod} prod, {stale} stale, {pending} pending_change)\n  \
         Local Security Audit: score={}/100 grade={} ({} critical, {} warning)\n\
         {pqc_line}",
        conns.len(),
        audit.score,
        audit.grade,
        audit.total_critical,
        audit.total_warning,
    ))
}

fn format_failed_run_excerpt(
    job_name: &str,
    run: &ScheduleRun,
    targets: &[ScheduleRunTarget],
    first_code: &mut i32,
) -> String {
    let err_part = run
        .error_message
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(|e| format!(" error={}", slice_utf8(e, 240, false)))
        .unwrap_or_default();
    let mut s = format!(
        "- job={job_name} run={} status={} summary={}{err_part}\n",
        run.id,
        run.status.as_str(),
        slice_utf8(&run.summary, 240, false)
    );

    for t in targets
        .iter()
        .filter(|t| is_failing_target(t.status))
        .take(5)
    {
        if *first_code == 1
            && let Some(code) = t.exit_code
            && code != 0
        {
            *first_code = code;
        }
        let err_tail = slice_utf8(t.stderr_text.trim(), 400, true);
        let out_tail = slice_utf8(t.stdout_text.trim(), 200, true);
        let detail = if !err_tail.is_empty() {
            format!(" stderr={err_tail}")
        } else if !out_tail.is_empty() {
            format!(" stdout={out_tail}")
        } else {
            String::new()
        };
        s.push_str(&format!(
            "  target={} status={} exit={:?}{detail}\n",
            t.target_name,
            t.status.as_str(),
            t.exit_code
        ));
    }
    s
}

fn build_post_mortem_context(
    job: &ScheduledJob,
    run: &ScheduleRun,
    targets: &[ScheduleRunTarget],
) -> (String, i32) {
    let mut buf = format!(
        "Job: {} ({})\nRun: {} status={} attempt={}\n",
        job.name,
        job.action.kind().as_str(),
        run.id,
        run.status.as_str(),
        run.attempt
    );
    buf.truncate(slice_utf8(&buf, MAX_CONTEXT_BYTES, false).len());
    if !run.summary.trim().is_empty() {
        push_bounded(
            &mut buf,
            &format!("Run summary: {}\n", run.summary.trim()),
            MAX_CONTEXT_BYTES,
        );
    }
    if let Some(err) = run.error_message.as_deref().map(str::trim)
        && !err.is_empty()
    {
        push_bounded(&mut buf, &format!("Run error: {err}\n"), MAX_CONTEXT_BYTES);
    }

    let include_all = job.ai_analysis_mode == AiAnalysisMode::Always;
    let mut rep_exit: Option<i32> = None;
    for t in targets {
        if buf.len() >= MAX_CONTEXT_BYTES {
            break;
        }
        let failing = is_failing_target(t.status);
        if !include_all && !failing {
            continue;
        }
        if failing
            && rep_exit.is_none()
            && let Some(code) = t.exit_code
            && code != 0
        {
            rep_exit = Some(code);
        }
        let mut block = format!(
            "\n[target={} status={} exit={:?} duration_ms={:?}]\n",
            t.target_name,
            t.status.as_str(),
            t.exit_code,
            t.duration_ms
        );
        let err_tail = slice_utf8(t.stderr_text.trim(), MAX_TARGET_EXCERPT_BYTES, true);
        if !err_tail.is_empty() {
            block.push_str(&format!("stderr:\n{err_tail}\n"));
        }
        let out_cap = if failing {
            MAX_TARGET_EXCERPT_BYTES
        } else {
            512
        };
        let out_tail = slice_utf8(t.stdout_text.trim(), out_cap, true);
        if !out_tail.is_empty() {
            block.push_str(&format!("stdout:\n{out_tail}\n"));
        }
        push_bounded(&mut buf, &block, MAX_CONTEXT_BYTES);
    }
    (
        buf,
        rep_exit.unwrap_or_else(|| i32::from(run.status.is_failure())),
    )
}

fn is_failing_target(status: TargetRunStatus) -> bool {
    matches!(
        status,
        TargetRunStatus::Failed
            | TargetRunStatus::TimedOut
            | TargetRunStatus::AuthRequired
            | TargetRunStatus::PendingChangeBlocked
            | TargetRunStatus::ProdBlocked
    )
}

fn describe_job_action(action: &JobAction) -> String {
    match action {
        JobAction::Command { command, .. } => command.clone(),
        JobAction::Snippet { snippet_id, .. } => format!("snippet:{snippet_id}"),
        _ => action.kind().as_str().to_string(),
    }
}

fn push_bounded(buf: &mut String, addition: &str, max_bytes: usize) {
    if buf.len() < max_bytes && !addition.is_empty() {
        buf.push_str(slice_utf8(addition, max_bytes - buf.len(), false));
    }
}

fn slice_utf8(s: &str, max_bytes: usize, from_tail: bool) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    if from_tail {
        let mut start = s.len() - max_bytes;
        while start < s.len() && !s.is_char_boundary(start) {
            start += 1;
        }
        &s[start..]
    } else {
        let mut end = max_bytes;
        while end > 0 && !s.is_char_boundary(end) {
            end -= 1;
        }
        &s[..end]
    }
}
