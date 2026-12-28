//! Mutating scheduler MCP tools: `schedule_create`, `schedule_toggle`, `schedule_trigger`.

use super::super::convert::reds;
use super::super::exec::MAX_COMMAND_BYTES;
use super::super::inputs::{ScheduleCreateArgs, ScheduleToggleArgs, ScheduleTriggerArgs};
use super::super::outputs::{NOTICE, ScheduleCreateOut, ScheduleToggleOut, ScheduleTriggerOut};
use super::{
    Redact, check_write, emit_out, fail, format_targets, inv, load_job, non_empty, open_db,
    parse_opt, ts,
};
use crate::database::Database;
use crate::models::{
    AiAnalysisMode, ConcurrencyPolicy, JobAction, MissedRunPolicy, NotifyPolicy, ScheduleKind,
    ScheduleTimezone, ScheduledJob, TargetSelector, TriggerKind,
};
use crate::services::ai::mcp::context::{RunContext, ToolError, ToolResult};
use crate::services::ai::types::{HostFacts, ToolName};
use crate::services::scheduler::{TriggerOutcome, cron, runner_id, trigger_job_now};
use chrono::Utc;
use serde_json::{Value, json};
use std::sync::Arc;
use uuid::Uuid;

fn reject_webhook_keys(v: &Value, path: &str) -> Result<(), ToolError> {
    match v {
        Value::Object(map) => {
            for (k, val) in map {
                let l = k.to_ascii_lowercase();
                if l.contains("webhook")
                    || matches!(l.as_str(), "notify" | "notify_json" | "secret_ref")
                {
                    return Err(ToolError::Invalid(format!(
                        "raw webhook or notification field '{path}.{k}' is rejected by schedule_create"
                    )));
                }
                reject_webhook_keys(val, &format!("{path}.{k}"))?;
            }
        }
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                reject_webhook_keys(item, &format!("{path}[{i}]"))?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub(in crate::services::ai::mcp::tools) async fn schedule_create(
    ctx: &Arc<RunContext>,
    a: ScheduleCreateArgs,
) -> ToolResult {
    let name = non_empty(&a.name, "job name")?;
    if name.chars().any(char::is_control) {
        return Err(ToolError::Invalid(
            "job name must not contain control characters".into(),
        ));
    }
    reject_webhook_keys(&a.action, "action")?;
    reject_webhook_keys(&a.target, "target")?;

    let now = Utc::now();
    let schedule_kind = ScheduleKind::parse(&a.schedule_kind).ok_or_else(|| {
        ToolError::Invalid(format!("invalid schedule_kind '{}'", a.schedule_kind))
    })?;
    let timezone = parse_opt(
        a.timezone.as_deref(),
        ScheduleTimezone::Local,
        ScheduleTimezone::parse,
        "timezone",
    )?;
    let schedule_expr = cron::normalize_schedule_input(schedule_kind, &a.schedule_expr, now)
        .map_err(inv("invalid schedule_expr"))?;
    let action: JobAction = serde_json::from_value(a.action).map_err(inv("invalid action"))?;
    if let JobAction::Command { command, .. } = &action {
        non_empty(command, "command action")?;
        if command.len() > MAX_COMMAND_BYTES {
            return Err(ToolError::Invalid(format!(
                "command is longer than {MAX_COMMAND_BYTES} bytes"
            )));
        }
    }
    let target: TargetSelector = serde_json::from_value(a.target).map_err(inv("invalid target"))?;
    let concurrency_policy = parse_opt(
        a.concurrency_policy.as_deref(),
        ConcurrencyPolicy::Skip,
        ConcurrencyPolicy::parse,
        "concurrency_policy",
    )?;
    let missed_run_policy = parse_opt(
        a.missed_run_policy.as_deref(),
        MissedRunPolicy::Skip,
        MissedRunPolicy::parse,
        "missed_run_policy",
    )?;
    let ai_analysis_mode = parse_opt(
        a.ai_analysis_mode.as_deref(),
        AiAnalysisMode::Off,
        AiAnalysisMode::parse,
        "ai_analysis_mode",
    )?;
    let timeout_secs = a.timeout_secs.unwrap_or(300);
    if timeout_secs == 0 {
        return Err(ToolError::Invalid(
            "timeout_secs must be greater than 0".into(),
        ));
    }
    let enabled = a.enabled.unwrap_or(true);
    let next_run_at = if enabled {
        cron::next_run_after(schedule_kind, &schedule_expr, timezone, now)
            .map_err(inv("compute next_run_at"))?
    } else {
        None
    };

    let call = ctx.new_call(
        ToolName::ScheduleCreate,
        None,
        None,
        None,
        json!({
            "name": name,
            "schedule_kind": schedule_kind.as_str(),
            "schedule_expr": schedule_expr,
            "action_kind": action.kind().as_str(),
            "allow_prod": a.allow_prod,
            "allow_destructive": a.allow_destructive,
        }),
    );
    check_write(ctx, &call, true)?;
    ctx.authorize(&call, None, &HostFacts::default()).await?;

    let job = ScheduledJob {
        id: Uuid::new_v4(),
        name,
        description: a.description,
        enabled,
        schedule_kind,
        schedule_expr,
        timezone,
        next_run_at,
        last_run_at: None,
        action,
        target,
        allow_prod: a.allow_prod,
        allow_destructive: a.allow_destructive,
        concurrency_policy,
        missed_run_policy,
        timeout_secs,
        max_retries: a.max_retries.unwrap_or(0),
        retry_backoff_secs: a.retry_backoff_secs.unwrap_or(30),
        ai_analysis_mode,
        notify: NotifyPolicy::default(),
        created_at: now,
        updated_at: now,
    };
    open_db(ctx)?.add_scheduled_job(&job).map_err(|e| {
        let msg = format!("{e:#}");
        if msg.contains("already exists") {
            ToolError::Invalid(msg)
        } else {
            ToolError::Failed(format!("create scheduled job: {msg}"))
        }
    })?;
    let out = ScheduleCreateOut {
        id: job.id.to_string(),
        name: job.name,
        enabled: job.enabled,
        schedule_kind: job.schedule_kind.as_str().to_string(),
        schedule_expr: job.schedule_expr.clone(),
        timezone: job.timezone.as_str().to_string(),
        human_schedule: cron::describe_human(job.schedule_kind, &job.schedule_expr, job.timezone),
        action_kind: job.action.kind().as_str().to_string(),
        next_run_at: job.next_run_at.map(ts),
        allow_prod: job.allow_prod,
        allow_destructive: job.allow_destructive,
    };
    emit_out(ctx, &call, out, Vec::new())
}

pub(in crate::services::ai::mcp::tools) async fn schedule_toggle(
    ctx: &Arc<RunContext>,
    a: ScheduleToggleArgs,
) -> ToolResult {
    let job_ref = non_empty(&a.job, "job")?;
    let call = ctx.new_call(
        ToolName::ScheduleToggle,
        None,
        None,
        None,
        json!({ "job": job_ref, "enabled": a.enabled }),
    );
    check_write(ctx, &call, true)?;
    ctx.authorize(&call, None, &HostFacts::default()).await?;

    let (job, next_run_at) = {
        let db = open_db(ctx)?;
        let job = load_job(&db, &job_ref)?;
        let next = if a.enabled {
            cron::next_run_after(
                job.schedule_kind,
                &job.schedule_expr,
                job.timezone,
                Utc::now(),
            )
            .map_err(inv("compute next_run_at"))?
        } else {
            None
        };
        db.set_scheduled_job_enabled(&job.id.to_string(), a.enabled, next)
            .map_err(fail("update scheduled job"))?;
        (job, next)
    };
    emit_out(
        ctx,
        &call,
        ScheduleToggleOut {
            id: job.id.to_string(),
            name: job.name,
            enabled: a.enabled,
            next_run_at: next_run_at.map(ts),
        },
        Vec::new(),
    )
}

pub(in crate::services::ai::mcp::tools) async fn schedule_trigger(
    ctx: &Arc<RunContext>,
    a: ScheduleTriggerArgs,
) -> ToolResult {
    let job_ref = non_empty(&a.job, "job")?;
    let call = ctx.new_call(
        ToolName::ScheduleTrigger,
        None,
        None,
        None,
        json!({ "job": job_ref, "dry_run": a.dry_run }),
    );
    check_write(ctx, &call, !a.dry_run)?;
    ctx.authorize(&call, None, &HostFacts::default()).await?;

    let job = load_job(&open_db(ctx)?, &job_ref)?;
    let trigger_kind = if a.dry_run {
        TriggerKind::DryRun
    } else {
        TriggerKind::Mcp
    };
    let (config, job_clone, runner) = (ctx.config.clone(), job.clone(), runner_id());

    let (outcome, raw_targets) = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let db = Database::new(&config)?;
        let outcome = rt.block_on(trigger_job_now(
            &db,
            &config,
            &job_clone,
            trigger_kind,
            &runner,
        ))?;
        let run_id = match &outcome {
            TriggerOutcome::Started(r)
            | TriggerOutcome::Queued(r)
            | TriggerOutcome::SkippedOverlap(r) => r.id,
        };
        Ok((outcome, db.list_schedule_run_targets(run_id)?))
    })
    .await
    .map_err(fail("schedule trigger join error"))?
    .map_err(fail("schedule trigger"))?;

    let (outcome_label, run) = match outcome {
        TriggerOutcome::Started(r) => ("started", r),
        TriggerOutcome::Queued(r) => ("queued", r),
        TriggerOutcome::SkippedOverlap(r) => ("skipped_overlap", r),
    };
    let mut rc = Redact(ctx, Vec::new());
    let summary = rc.text(&run.summary);
    let error_message = run.error_message.as_deref().map(|s| rc.text(s));
    let targets = format_targets(raw_targets, &mut rc);
    let merged = rc.finish();
    let out = ScheduleTriggerOut {
        job_id: job.id.to_string(),
        job_name: job.name,
        run_id: run.id.to_string(),
        outcome: outcome_label.to_string(),
        status: run.status.as_str().to_string(),
        dry_run: a.dry_run,
        summary,
        error_message,
        targets,
        redactions: reds(&merged),
        notice: NOTICE.into(),
    };
    emit_out(ctx, &call, out, merged)
}
