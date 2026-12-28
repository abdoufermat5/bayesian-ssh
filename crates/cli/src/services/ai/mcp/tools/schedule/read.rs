//! Read-only scheduler MCP tools: `schedule_list`, `schedule_get`, `schedule_history`.

use super::super::convert::reds;
use super::super::inputs::{ScheduleGetArgs, ScheduleHistoryArgs, ScheduleListArgs};
use super::super::outputs::{
    NOTICE, ScheduleGetOut, ScheduleHistoryOut, ScheduleJobSummaryOut, ScheduleListOut,
    ScheduleRunOut,
};
use super::{
    Redact, emit_out, fail, format_run, format_targets, inv, load_job, non_empty, open_db, ts,
};
use crate::models::ActionKind;
use crate::services::ai::mcp::context::{RunContext, ToolError, ToolResult};
use crate::services::ai::types::{HostFacts, ToolName};
use crate::services::scheduler::cron;
use chrono::Utc;
use serde_json::{Value, json};
use std::sync::Arc;

pub(in crate::services::ai::mcp::tools) async fn schedule_list(
    ctx: &Arc<RunContext>,
    a: ScheduleListArgs,
) -> ToolResult {
    let action_filter = a
        .action_kind
        .as_deref()
        .map(|s| {
            ActionKind::parse(s)
                .ok_or_else(|| ToolError::Invalid(format!("invalid action_kind '{s}'")))
        })
        .transpose()?;
    let call = ctx.new_call(
        ToolName::ScheduleList,
        None,
        None,
        None,
        json!({ "enabled": a.enabled, "action_kind": a.action_kind, "query": a.query }),
    );
    ctx.authorize(&call, None, &HostFacts::default()).await?;

    let (all_jobs, latest_runs) = {
        let db = open_db(ctx)?;
        (
            db.list_scheduled_jobs()
                .map_err(fail("list scheduled jobs"))?,
            db.latest_runs_by_job().map_err(fail("query latest runs"))?,
        )
    };
    let q_filter = a
        .query
        .as_deref()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty());
    let mut rc = Redact(ctx, Vec::new());
    let mut jobs = Vec::new();
    for job in all_jobs {
        if a.enabled.is_some_and(|e| job.enabled != e)
            || action_filter.is_some_and(|k| job.action.kind() != k)
        {
            continue;
        }
        if let Some(q) = q_filter.as_deref()
            && !job.name.to_lowercase().contains(q)
            && !job.description.to_lowercase().contains(q)
        {
            continue;
        }
        let human = cron::describe_human(job.schedule_kind, &job.schedule_expr, job.timezone);
        jobs.push(ScheduleJobSummaryOut {
            id: job.id.to_string(),
            name: rc.text(&job.name),
            description: rc.text(&job.description),
            enabled: job.enabled,
            schedule_kind: job.schedule_kind.as_str().to_string(),
            schedule_expr: rc.text(&job.schedule_expr),
            timezone: job.timezone.as_str().to_string(),
            human_schedule: rc.text(&human),
            action_kind: job.action.kind().as_str().to_string(),
            next_run_at: job.next_run_at.map(ts),
            last_run_at: job.last_run_at.map(ts),
            allow_prod: job.allow_prod,
            allow_destructive: job.allow_destructive,
            last_run_status: latest_runs
                .get(&job.id)
                .map(|r| r.status.as_str().to_string()),
        });
    }
    let merged = rc.finish();
    let count = jobs.len();
    emit_out(
        ctx,
        &call,
        ScheduleListOut {
            jobs,
            count,
            redactions: reds(&merged),
        },
        merged,
    )
}

pub(in crate::services::ai::mcp::tools) async fn schedule_get(
    ctx: &Arc<RunContext>,
    a: ScheduleGetArgs,
) -> ToolResult {
    let job_ref = non_empty(&a.job, "job")?;
    let call = ctx.new_call(
        ToolName::ScheduleGet,
        None,
        None,
        None,
        json!({ "job": job_ref }),
    );
    ctx.authorize(&call, None, &HostFacts::default()).await?;

    let job = load_job(&open_db(ctx)?, &job_ref)?;
    let human = cron::describe_human(job.schedule_kind, &job.schedule_expr, job.timezone);
    let next_runs = cron::next_runs(
        job.schedule_kind,
        &job.schedule_expr,
        job.timezone,
        Utc::now(),
        5,
    )
    .unwrap_or_default()
    .into_iter()
    .map(ts)
    .collect();
    let mut action = serde_json::to_value(&job.action).unwrap_or(Value::Null);
    let mut target = serde_json::to_value(&job.target).unwrap_or(Value::Null);
    let mut rc = Redact(ctx, Vec::new());
    rc.value(&mut action);
    rc.value(&mut target);
    let (name, description, schedule_expr, human_schedule) = (
        rc.text(&job.name),
        rc.text(&job.description),
        rc.text(&job.schedule_expr),
        rc.text(&human),
    );
    let merged = rc.finish();
    let out = ScheduleGetOut {
        id: job.id.to_string(),
        name,
        description,
        enabled: job.enabled,
        schedule_kind: job.schedule_kind.as_str().to_string(),
        schedule_expr,
        timezone: job.timezone.as_str().to_string(),
        human_schedule,
        next_run_at: job.next_run_at.map(ts),
        last_run_at: job.last_run_at.map(ts),
        next_runs,
        action_kind: job.action.kind().as_str().to_string(),
        action,
        target,
        allow_prod: job.allow_prod,
        allow_destructive: job.allow_destructive,
        concurrency_policy: job.concurrency_policy.as_str().to_string(),
        missed_run_policy: job.missed_run_policy.as_str().to_string(),
        timeout_secs: job.timeout_secs,
        max_retries: job.max_retries,
        retry_backoff_secs: job.retry_backoff_secs,
        ai_analysis_mode: job.ai_analysis_mode.as_str().to_string(),
        notify_enabled: job.notify.enabled,
        created_at: ts(job.created_at),
        updated_at: ts(job.updated_at),
        redactions: reds(&merged),
    };
    emit_out(ctx, &call, out, merged)
}

pub(in crate::services::ai::mcp::tools) async fn schedule_history(
    ctx: &Arc<RunContext>,
    a: ScheduleHistoryArgs,
) -> ToolResult {
    let limit = a.limit.unwrap_or(20).clamp(1, 100) as usize;
    let call = ctx.new_call(
        ToolName::ScheduleHistory,
        None,
        None,
        None,
        json!({ "job": a.job, "run_id": a.run_id, "limit": limit }),
    );
    ctx.authorize(&call, None, &HostFacts::default()).await?;

    let (raw_runs, raw_targets) = {
        let db = open_db(ctx)?;
        let job_id = a
            .job
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|r| load_job(&db, r).map(|j| j.id))
            .transpose()?;
        if let Some(run_ref) = a.run_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let run = db
                .schedule_run(run_ref)
                .map_err(inv("lookup schedule run"))?
                .ok_or_else(|| ToolError::Invalid(format!("schedule run '{run_ref}' not found")))?;
            if job_id.is_some_and(|jid| run.job_id != jid) {
                return Err(ToolError::Invalid(
                    "schedule run does not belong to job".into(),
                ));
            }
            let targets = db
                .list_schedule_run_targets(run.id)
                .map_err(fail("list run targets"))?;
            (vec![run], targets)
        } else {
            (
                db.list_schedule_runs(job_id, limit)
                    .map_err(fail("list runs"))?,
                Vec::new(),
            )
        }
    };
    let mut rc = Redact(ctx, Vec::new());
    let runs: Vec<ScheduleRunOut> = raw_runs
        .into_iter()
        .map(|r| format_run(r, &mut rc))
        .collect();
    let targets = format_targets(raw_targets, &mut rc);
    let merged = rc.finish();
    let count = runs.len();
    emit_out(
        ctx,
        &call,
        ScheduleHistoryOut {
            runs,
            count,
            targets,
            redactions: reds(&merged),
            notice: NOTICE.into(),
        },
        merged,
    )
}
