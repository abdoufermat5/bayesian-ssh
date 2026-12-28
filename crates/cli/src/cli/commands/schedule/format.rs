//! Job formatting and JSON serialization helpers for `bssh schedule`.

use std::collections::HashMap;

use chrono::{DateTime, Local, Utc};
use serde::Serialize;
use uuid::Uuid;

use crate::cli::utils::{format_duration, truncate_display};
use crate::models::{
    JobAction, RunStatus, ScheduleKind, ScheduleRun, ScheduledJob, TargetSelector,
};
use crate::services::scheduler::cron;
use crate::ui::{Glyph, KvList, Style, Table, Tone, duration_ms, heading, short_id};

#[derive(Debug, Serialize)]
pub struct JobListJsonItem {
    #[serde(flatten)]
    pub job: ScheduledJob,
    pub human_schedule: String,
    pub last_run_status: Option<RunStatus>,
}

#[derive(Debug, Serialize)]
pub struct JobShowJson {
    #[serde(flatten)]
    pub job: ScheduledJob,
    pub human_schedule: String,
    pub next_runs: Vec<DateTime<Utc>>,
    pub last_run: Option<ScheduleRun>,
}

pub fn build_job_list_json(
    jobs: &[ScheduledJob],
    latest_runs: &HashMap<Uuid, ScheduleRun>,
) -> Vec<JobListJsonItem> {
    jobs.iter()
        .map(|job| JobListJsonItem {
            human_schedule: cron::describe_human(
                job.schedule_kind,
                &job.schedule_expr,
                job.timezone,
            ),
            last_run_status: latest_runs.get(&job.id).map(|r| r.status),
            job: job.clone(),
        })
        .collect()
}

pub fn build_job_show_json(
    job: &ScheduledJob,
    human_schedule: String,
    next_runs: Vec<DateTime<Utc>>,
    last_run: Option<ScheduleRun>,
) -> JobShowJson {
    JobShowJson {
        job: job.clone(),
        human_schedule,
        next_runs,
        last_run,
    }
}

pub fn render_job_list(
    jobs: &[ScheduledJob],
    latest_runs: &HashMap<Uuid, ScheduleRun>,
    style: &Style,
) -> String {
    if jobs.is_empty() {
        let msg = format!("{} No scheduled jobs.", style.mark(Glyph::Dot));
        let hint = style.paint(
            Tone::Dim,
            "Create one with `bssh schedule add <name> --preset hourly --cmd \"uptime\" --all`.",
        );
        return format!("{msg}\n  {hint}\n");
    }

    let mut out = String::new();
    out.push_str(&heading(
        style,
        "Scheduled Jobs",
        Some(&jobs.len().to_string()),
    ));
    out.push('\n');

    let mut table = Table::new(&[
        "NAME",
        "STATE",
        "SCHEDULE",
        "ACTION",
        "TARGET",
        "NEXT RUN",
        "LAST STATUS",
    ]);

    for job in jobs {
        let state = if job.enabled {
            style.paint(Tone::Ok, "enabled")
        } else {
            style.paint(Tone::Dim, "disabled")
        };
        let sched = format_schedule_brief(job);
        let next = job
            .next_run_at
            .map(format_ts_local)
            .unwrap_or_else(|| style.paint(Tone::Dim, "-"));
        let last_status = latest_runs
            .get(&job.id)
            .map(|r| paint_run_status(style, r.status))
            .unwrap_or_else(|| style.paint(Tone::Dim, "-"));

        table.row(vec![
            style.paint(Tone::Strong, &job.name),
            state,
            truncate_display(&sched, 28),
            job.action.kind().as_str().to_string(),
            format_target_brief(&job.target),
            next,
            last_status,
        ]);
    }

    out.push_str(table.render(style).trim_end_matches('\n'));
    out.push_str(&format!(
        "\n\n{}\n",
        style.paint(Tone::Dim, &format!("Total: {} job(s)", jobs.len()))
    ));
    out
}

pub fn render_job_show(
    job: &ScheduledJob,
    human_schedule: &str,
    next_runs: &[DateTime<Utc>],
    last_run: Option<&ScheduleRun>,
    style: &Style,
) -> String {
    let mut out = String::new();
    let meta = format!("id {}", job.id);
    out.push_str(&heading(style, &job.name, Some(&meta)));
    out.push_str("\n\n");

    let mut kv = KvList::new();
    kv.push(
        "State",
        if job.enabled {
            style.paint(Tone::Ok, "enabled")
        } else {
            style.paint(Tone::Dim, "disabled")
        },
    );
    if !job.description.is_empty() {
        kv.push("Description", job.description.clone());
    }
    kv.push(
        "Schedule",
        format!(
            "{} '{}' ({})",
            job.schedule_kind, job.schedule_expr, job.timezone
        ),
    );
    kv.push("Explanation", human_schedule.to_string());
    kv.push(
        "Next run",
        job.next_run_at
            .map(format_ts_with_rel)
            .unwrap_or_else(|| style.paint(Tone::Dim, "none")),
    );
    if let Some(last) = job.last_run_at {
        kv.push("Last run", format_ts_with_rel(last));
    }
    if let Some(run) = last_run {
        kv.push(
            "Last outcome",
            format!(
                "{} ({})",
                paint_run_status(style, run.status),
                short_id(&run.id.to_string())
            ),
        );
    }
    kv.push("Action", format_action_detail(&job.action));
    kv.push("Target", format_target_detail(&job.target));
    kv.push(
        "Guardrails",
        format!(
            "allow_prod={}, allow_destructive={}",
            job.allow_prod, job.allow_destructive
        ),
    );
    kv.push(
        "Policies",
        format!(
            "concurrency={}, missed={}, timeout={}s, retries={} (backoff {}s)",
            job.concurrency_policy,
            job.missed_run_policy,
            job.timeout_secs,
            job.max_retries,
            job.retry_backoff_secs
        ),
    );
    kv.push("AI analysis", job.ai_analysis_mode.as_str().to_string());
    let notify_desc = if job.notify.enabled {
        format!(
            "enabled (preset={}, on_failure={}, on_success={}, desktop={}, allow_localhost={}, secret={})",
            job.notify.preset,
            job.notify.on_failure,
            job.notify.on_success,
            job.notify.desktop_notify,
            job.notify.allow_localhost,
            job.notify.secret_ref.as_deref().unwrap_or("none")
        )
    } else {
        "disabled".to_string()
    };
    kv.push("Notifications", notify_desc);
    kv.push("Created", format_ts_local(job.created_at));
    kv.push("Updated", format_ts_local(job.updated_at));

    out.push_str(kv.render(style).trim_end_matches('\n'));
    out.push('\n');

    out.push_str(&format!("\n{}\n", style.label("Next 5 Scheduled Runs")));
    if !job.enabled {
        out.push_str(&format!(
            "  {}\n",
            style.paint(Tone::Dim, "Job is disabled; enable it to schedule runs.")
        ));
    } else if next_runs.is_empty() {
        out.push_str(&format!(
            "  {}\n",
            style.paint(Tone::Dim, "No future runs scheduled.")
        ));
    } else {
        for (idx, ts) in next_runs.iter().enumerate() {
            out.push_str(&format!(
                "  {} {}\n",
                style.paint(Tone::Dim, &format!("{}.", idx + 1)),
                format_ts_local(*ts)
            ));
        }
    }
    out
}

fn format_schedule_brief(job: &ScheduledJob) -> String {
    match job.schedule_kind {
        ScheduleKind::Cron => format!("{} ({})", job.schedule_expr, job.timezone),
        ScheduleKind::Preset => format!("preset:{} ({})", job.schedule_expr, job.timezone),
        ScheduleKind::Once => format!("once:{}", job.schedule_expr),
    }
}

fn format_target_brief(target: &TargetSelector) -> String {
    match target {
        TargetSelector::Hosts(ids) => format!("{} host(s)", ids.len()),
        TargetSelector::Tag(t) => format!("tag:{t}"),
        TargetSelector::Group(g) => format!("group:{g}"),
        TargetSelector::AllHosts => "all".to_string(),
        TargetSelector::WorkspaceLocal => "local".to_string(),
    }
}

fn format_target_detail(target: &TargetSelector) -> String {
    match target {
        TargetSelector::Hosts(ids) => {
            let list: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
            format!("hosts [{}]", list.join(", "))
        }
        TargetSelector::Tag(t) => format!("tag '{t}'"),
        TargetSelector::Group(g) => format!("group '{g}'"),
        TargetSelector::AllHosts => "all SSH hosts".to_string(),
        TargetSelector::WorkspaceLocal => "workspace-local".to_string(),
    }
}

fn format_action_detail(action: &JobAction) -> String {
    match action {
        JobAction::Snippet { snippet_id, params } => {
            format!("snippet {snippet_id} ({} param(s))", params.len())
        }
        JobAction::Command { command, shell } => match shell.as_deref() {
            Some(sh) => format!("command ({sh}): {command}"),
            None => format!("command: {command}"),
        },
        JobAction::InventorySync { source_ids } => {
            if source_ids.is_empty() {
                "inventory_sync (all non-team sources)".to_string()
            } else {
                format!("inventory_sync ({} source(s))", source_ids.len())
            }
        }
        JobAction::PqcAudit {
            fail_on_classical,
            include_local_audit,
        } => format!(
            "pqc_audit (fail_on_classical={fail_on_classical}, local={include_local_audit})"
        ),
        JobAction::VaultBackup {
            output_dir,
            keep_last,
            encrypt_export,
        } => format!(
            "vault_backup (dir={}, keep_last={keep_last}, encrypt={encrypt_export})",
            output_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "<default>".into())
        ),
        JobAction::TunnelHealth {
            tunnel_ids,
            auto_restart,
        } => format!(
            "tunnel_health (tunnels={}, auto_restart={auto_restart})",
            if tunnel_ids.is_empty() {
                "all".to_string()
            } else {
                tunnel_ids.len().to_string()
            }
        ),
        JobAction::AiSummary {
            lookback_hours,
            include_pqc,
            include_failed_runs,
            use_llm,
        } => format!(
            "ai_summary (lookback={lookback_hours}h, pqc={include_pqc}, failed={include_failed_runs}, llm={use_llm})"
        ),
    }
}

pub(super) fn format_ts_local(ts: DateTime<Utc>) -> String {
    ts.with_timezone(&Local)
        .format("%Y-%m-%d %H:%M:%S")
        .to_string()
}

fn format_ts_with_rel(ts: DateTime<Utc>) -> String {
    format!("{} ({})", format_ts_local(ts), format_duration(ts))
}

pub(super) fn format_run_duration(ms: Option<i64>) -> String {
    match ms {
        Some(v) if v >= 0 => duration_ms(v as u64),
        _ => "-".to_string(),
    }
}

pub fn paint_run_status(style: &Style, status: RunStatus) -> String {
    let tone = match status {
        RunStatus::Succeeded => Tone::Ok,
        RunStatus::Running | RunStatus::Queued => Tone::Info,
        RunStatus::PartialFailure | RunStatus::SkippedOverlap | RunStatus::Cancelled => Tone::Warn,
        RunStatus::Failed | RunStatus::TimedOut | RunStatus::BlockedGuardrail => Tone::Bad,
    };
    style.paint(tone, status.as_str())
}
