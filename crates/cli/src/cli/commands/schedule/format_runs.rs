//! Run, history, logs, tick, and OS-timer formatting helpers for `bssh schedule`.

use std::collections::HashMap;

use serde::Serialize;
use uuid::Uuid;

use super::format::{format_run_duration, format_ts_local, paint_run_status};
use crate::cli::utils::truncate_display;
use crate::models::{RunStatus, ScheduleRun, ScheduleRunTarget, ScheduledJob, TargetRunStatus};
use crate::services::ai::synthesis::ErrorDiagnosisResult;
use crate::services::scheduler::{TickOutcome, TimerInstallResult};
use crate::ui::{Glyph, KvList, Style, Table, Tone, heading, short_id};

#[derive(Debug, Serialize)]
pub struct HistoryJsonItem {
    #[serde(flatten)]
    pub run: ScheduleRun,
    pub job_name: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct LogsJson {
    pub job_name: Option<String>,
    pub run: ScheduleRun,
    pub targets: Vec<ScheduleRunTarget>,
}

pub fn build_history_json(
    runs: &[ScheduleRun],
    job_names: &HashMap<Uuid, String>,
) -> Vec<HistoryJsonItem> {
    runs.iter()
        .map(|run| HistoryJsonItem {
            job_name: job_names.get(&run.job_id).cloned(),
            run: run.clone(),
        })
        .collect()
}

pub fn build_logs_json(
    job: Option<&ScheduledJob>,
    run: &ScheduleRun,
    targets: &[ScheduleRunTarget],
) -> LogsJson {
    LogsJson {
        job_name: job.map(|j| j.name.clone()),
        run: run.clone(),
        targets: targets.to_vec(),
    }
}

pub fn render_run_outcome(
    job: &ScheduledJob,
    run: &ScheduleRun,
    targets: &[ScheduleRunTarget],
    style: &Style,
) -> String {
    let mut out = String::new();
    let meta = format!("run {}", short_id(&run.id.to_string()));
    out.push_str(&heading(style, &job.name, Some(&meta)));
    out.push_str("\n\n");

    let mut kv = KvList::new();
    kv.push("Status", paint_run_status(style, run.status));
    kv.push("Trigger", run.trigger_kind.as_str().to_string());
    kv.push("Duration", format_run_duration(run.duration_ms));
    if !run.summary.is_empty() {
        kv.push("Summary", run.summary.clone());
    }
    if let Some(err) = run.error_message.as_deref() {
        kv.push("Error", style.paint(Tone::Bad, err));
    }
    out.push_str(kv.render(style).trim_end_matches('\n'));
    out.push('\n');

    if let Some(diag) = &run.ai_diagnosis {
        out.push_str(&render_diagnosis(diag, style));
    }

    if !targets.is_empty() {
        out.push_str(&format!("\n{}\n", style.label("Targets")));
        let mut table = Table::new(&["TARGET", "STATUS", "EXIT", "DURATION", "OUTPUT"]);
        for t in targets {
            let preview = if !t.stderr_text.trim().is_empty() {
                t.stderr_text.lines().next().unwrap_or("").trim()
            } else {
                t.stdout_text.lines().next().unwrap_or("").trim()
            };
            let exit = t
                .exit_code
                .map(|c| c.to_string())
                .unwrap_or_else(|| "-".to_string());
            table.row(vec![
                style.paint(Tone::Strong, &t.target_name),
                paint_target_status(style, t.status),
                exit,
                format_run_duration(t.duration_ms),
                truncate_display(preview, 48),
            ]);
        }
        out.push_str(table.render(style).trim_end_matches('\n'));
        out.push('\n');
    }

    out
}

pub fn render_history(
    runs: &[ScheduleRun],
    job_names: &HashMap<Uuid, String>,
    filter: Option<&str>,
    style: &Style,
) -> String {
    if runs.is_empty() {
        let msg = match filter {
            Some(name) => format!(
                "{} No schedule runs found for '{name}'.",
                style.mark(Glyph::Dot)
            ),
            None => format!("{} No schedule runs recorded.", style.mark(Glyph::Dot)),
        };
        return format!("{msg}\n");
    }

    let dot = style.glyph(Glyph::Dot);
    let meta = match filter {
        Some(name) => format!("{} {dot} job: {name}", runs.len()),
        None => runs.len().to_string(),
    };

    let mut out = String::new();
    out.push_str(&heading(style, "Schedule History", Some(&meta)));
    out.push('\n');

    let mut table = Table::new(&[
        "RUN ID", "JOB", "TRIGGER", "STATUS", "ATTEMPT", "DURATION", "STARTED", "SUMMARY",
    ]);
    for run in runs {
        let job_label = job_names
            .get(&run.job_id)
            .cloned()
            .unwrap_or_else(|| short_id(&run.job_id.to_string()));
        table.row(vec![
            style.paint(Tone::Dim, &short_id(&run.id.to_string())),
            style.paint(Tone::Strong, &job_label),
            run.trigger_kind.as_str().to_string(),
            paint_run_status(style, run.status),
            run.attempt.to_string(),
            format_run_duration(run.duration_ms),
            format_ts_local(run.started_at),
            truncate_display(&run.summary, 42),
        ]);
    }
    out.push_str(table.render(style).trim_end_matches('\n'));
    out.push('\n');
    out
}

pub fn render_logs(
    job: Option<&ScheduledJob>,
    run: &ScheduleRun,
    targets: &[ScheduleRunTarget],
    style: &Style,
) -> String {
    let mut out = String::new();
    let title = job.map(|j| j.name.as_str()).unwrap_or("Scheduled Run");
    let meta = format!("run {}", run.id);
    out.push_str(&heading(style, title, Some(&meta)));
    out.push_str("\n\n");

    let mut kv = KvList::new();
    kv.push("Status", paint_run_status(style, run.status));
    kv.push("Trigger", run.trigger_kind.as_str().to_string());
    kv.push("Attempt", run.attempt.to_string());
    kv.push("Runner", run.runner_id.clone());
    kv.push("Started", format_ts_local(run.started_at));
    if let Some(finished) = run.finished_at {
        kv.push("Finished", format_ts_local(finished));
    }
    kv.push("Duration", format_run_duration(run.duration_ms));
    if !run.summary.is_empty() {
        kv.push("Summary", run.summary.clone());
    }
    if let Some(err) = run.error_message.as_deref() {
        kv.push("Error", style.paint(Tone::Bad, err));
    }
    out.push_str(kv.render(style).trim_end_matches('\n'));
    out.push('\n');

    if let Some(diag) = &run.ai_diagnosis {
        out.push_str(&render_diagnosis(diag, style));
    }

    if targets.is_empty() {
        out.push_str(&format!(
            "\n{}\n",
            style.paint(Tone::Dim, "No per-target output recorded.")
        ));
        return out;
    }

    let rail = style.paint(Tone::Dim, style.glyph(Glyph::Rail));
    for t in targets {
        let mut details = vec![paint_target_status(style, t.status)];
        if let Some(code) = t.exit_code {
            details.push(format!("exit {code}"));
        }
        if t.duration_ms.is_some() {
            details.push(format_run_duration(t.duration_ms));
        }
        if t.truncated {
            details.push(style.paint(Tone::Warn, "truncated"));
        }
        out.push_str(&format!(
            "\n{} ({})\n",
            style.paint(Tone::Strong, &t.target_name),
            details.join(", ")
        ));
        if !t.stdout_text.is_empty() {
            out.push_str(&format!("  {}\n", style.label("stdout")));
            for line in t.stdout_text.lines() {
                out.push_str(&format!("  {rail} {line}\n"));
            }
        }
        if !t.stderr_text.is_empty() {
            out.push_str(&format!("  {}\n", style.label("stderr")));
            for line in t.stderr_text.lines() {
                out.push_str(&format!("  {rail} {}\n", style.paint(Tone::Bad, line)));
            }
        }
    }
    out
}

pub fn render_tick_outcome(outcome: &TickOutcome, style: &Style) -> String {
    let ok = outcome
        .completed_runs
        .iter()
        .filter(|r| r.status == RunStatus::Succeeded)
        .count();
    let fail = outcome
        .completed_runs
        .iter()
        .filter(|r| r.status.is_failure())
        .count();
    let mark = if fail > 0 {
        style.mark(Glyph::Bad)
    } else {
        style.mark(Glyph::Ok)
    };
    format!(
        "{mark} Scheduler tick complete: claimed={}, completed={} ({ok} ok, {fail} failed), \
         reaped_stale={}, skipped_missed={}, skipped_overlap={}, queued={}, pruned={}\n",
        outcome.claimed,
        outcome.completed_runs.len(),
        outcome.reaped_stale,
        outcome.skipped_missed,
        outcome.skipped_overlap,
        outcome.queued,
        outcome.pruned_runs
    )
}

pub fn render_timer_install(res: &TimerInstallResult, style: &Style) -> String {
    let mut out = format!(
        "{} [{}] {}\n",
        style.mark(Glyph::Ok),
        res.backend,
        res.message
    );
    for path in &res.unit_paths {
        out.push_str(&format!(
            "  {}\n",
            style.paint(Tone::Dim, &path.display().to_string())
        ));
    }
    out
}

fn render_diagnosis(diag: &ErrorDiagnosisResult, style: &Style) -> String {
    let mut out = format!("\n{}\n", style.label("AI Diagnosis"));
    let mut kv = KvList::new();
    kv.push("Root cause", style.paint(Tone::Strong, &diag.root_cause));
    kv.push("Risk level", diag.risk_level.clone());
    kv.push("Explanation", diag.explanation.clone());
    if let Some(fix) = &diag.suggested_fix {
        kv.push("Suggested fix", fix.clone());
    }
    if diag.redactions_applied > 0 {
        kv.push("Redactions", diag.redactions_applied.to_string());
    }
    out.push_str(kv.render(style).trim_end_matches('\n'));
    out.push('\n');
    out
}

fn paint_target_status(style: &Style, status: TargetRunStatus) -> String {
    let tone = match status {
        TargetRunStatus::Succeeded => Tone::Ok,
        TargetRunStatus::DryRun => Tone::Info,
        TargetRunStatus::PendingChangeBlocked | TargetRunStatus::ProdBlocked => Tone::Warn,
        TargetRunStatus::Failed | TargetRunStatus::TimedOut | TargetRunStatus::AuthRequired => {
            Tone::Bad
        }
    };
    style.paint(tone, status.as_str())
}
