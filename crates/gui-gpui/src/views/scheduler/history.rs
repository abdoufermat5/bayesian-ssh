//! Run History, per-target stdout/stderr viewer, and AI Diagnosis card.

use bayesian_ssh::models::{ScheduleRun, ScheduleRunTarget, TargetRunStatus};
use bayesian_ssh::services::ai::synthesis::ErrorDiagnosisResult;
use chrono::Local;
use gpui::{AnyElement, Context, FontWeight, Rgba, div, prelude::*, px};

use super::job_list::run_status_style;
use crate::app::BsshWorkspace;
use crate::components::badges::{pill_chip, section_eyebrow, status_dot};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

/// Renders the chronological run history and selected-run target logs.
pub(super) fn render_run_history(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let snap = &ws.core.scheduler_snapshot;
    let runs: &[ScheduleRun] = match ws
        .scheduler
        .selected_job_id
        .and_then(|id| snap.runs_by_job.get(&id))
    {
        Some(list) => list.as_slice(),
        None => snap.recent_runs.as_slice(),
    };

    let selected_run = ws
        .scheduler
        .selected_run_id
        .and_then(|id| runs.iter().find(|r| r.id == id))
        .or_else(|| runs.first());

    let mut scroll = div()
        .id("sched-history-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(14.0))
        .gap(px(10.0))
        .overflow_y_scroll();

    if runs.is_empty() {
        return scroll
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .py(px(48.0))
                    .gap(px(8.0))
                    .child(icon("terminal", 22.0, tokens.text_muted))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tokens.text_primary)
                            .child("No execution runs yet"),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(tokens.text_muted)
                            .child("Trigger a Run Now or Dry Run to inspect target output and diagnostics."),
                    ),
            )
            .into_any_element();
    }

    scroll = scroll.child(section_eyebrow(
        if ws.scheduler.selected_job_id.is_some() {
            "JOB RUN HISTORY"
        } else {
            "RECENT RUNS (ALL JOBS)"
        },
        tokens,
    ));

    let mut list = div().flex().flex_col().gap(px(6.0));
    for (idx, run) in runs.iter().enumerate() {
        let run_id = run.id;
        let is_selected = selected_run.is_some_and(|s| s.id == run_id);
        let (status_label, status_color) = run_status_style(run.status, tokens);
        let hover_wash = tokens.hover_wash();
        let ts = run
            .started_at
            .with_timezone(&Local)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();

        list = list.child(
            div()
                .id(("sched-run-row", idx))
                .flex()
                .flex_col()
                .p(px(10.0))
                .gap(px(5.0))
                .rounded(px(8.0))
                .bg(if is_selected {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.bg_base, 0.48)
                })
                .border_1()
                .border_color(if is_selected {
                    tokens.accent_sage
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.scheduler.selected_run_id = Some(run_id);
                    match this.core.load_run_targets(run_id) {
                        Ok(targets) => {
                            this.scheduler.selected_run_targets = targets;
                        }
                        Err(err) => {
                            this.scheduler.selected_run_targets.clear();
                            this.push_toast(format!("Failed to load target logs: {err}"));
                        }
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .child(status_dot(status_color, 5.5))
                                .child(pill_chip(status_label, status_color, tokens))
                                .child(pill_chip(
                                    run.trigger_kind.as_str(),
                                    tokens.accent_steel,
                                    tokens,
                                ))
                                .when(run.ai_diagnosis.is_some(), |el| {
                                    el.child(pill_chip("AI", tokens.ai_amber, tokens))
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .font_family(FONT_MONO)
                                .text_size(px(10.0))
                                .text_color(tokens.text_muted)
                                .child(format_run_duration(run.duration_ms))
                                .child(ts),
                        ),
                )
                .when(!run.summary.is_empty(), |el| {
                    el.child(
                        div()
                            .text_size(px(11.5))
                            .text_color(tokens.text_secondary)
                            .child(run.summary.clone()),
                    )
                })
                .when_some(run.error_message.as_ref(), |el, err| {
                    el.child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(10.5))
                            .text_color(tokens.status_err)
                            .child(err.clone()),
                    )
                }),
        );
    }
    scroll = scroll.child(list);

    if let Some(diag) = selected_run.and_then(|r| r.ai_diagnosis.as_ref()) {
        scroll = scroll.child(render_ai_diagnosis_card(diag, tokens));
    }

    scroll = scroll.child(section_eyebrow("TARGET RESULTS & LOGS", tokens));
    if ws.scheduler.selected_run_targets.is_empty() {
        scroll = scroll.child(
            div()
                .p(px(12.0))
                .rounded(px(8.0))
                .bg(tokens.tint(tokens.bg_base, 0.45))
                .border_1()
                .border_color(tokens.border_subtle)
                .text_size(px(11.0))
                .text_color(tokens.text_muted)
                .child("Click a run above to load per-target status and stdout/stderr logs."),
        );
    } else {
        for (idx, target) in ws.scheduler.selected_run_targets.iter().enumerate() {
            scroll = scroll.child(render_target_card(idx, target, tokens));
        }
    }

    scroll.into_any_element()
}

fn render_ai_diagnosis_card(diag: &ErrorDiagnosisResult, tokens: &PaletteTokens) -> AnyElement {
    let risk_color = match diag.risk_level.to_ascii_lowercase().as_str() {
        "high" | "critical" => tokens.status_err,
        "medium" => tokens.ai_amber,
        _ => tokens.status_ok,
    };

    div()
        .flex()
        .flex_col()
        .p(px(12.0))
        .gap(px(7.0))
        .rounded(px(9.0))
        .bg(tokens.tint(tokens.ai_amber, 0.08))
        .border_1()
        .border_color(tokens.tint(tokens.ai_amber, 0.30))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(icon("cpu", 13.0, tokens.ai_amber))
                        .child(section_eyebrow("AI DIAGNOSIS", tokens)),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .child(pill_chip(
                            diag.risk_level.to_ascii_uppercase(),
                            risk_color,
                            tokens,
                        ))
                        .when(diag.redactions_applied > 0, |el| {
                            el.child(pill_chip(
                                format!("{} redacted", diag.redactions_applied),
                                tokens.text_muted,
                                tokens,
                            ))
                        }),
                ),
        )
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tokens.text_primary)
                .child(diag.root_cause.clone()),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(tokens.text_secondary)
                .child(diag.explanation.clone()),
        )
        .when_some(diag.suggested_fix.as_ref(), |el, fix| {
            el.child(
                div()
                    .p(px(8.0))
                    .rounded(px(6.0))
                    .bg(tokens.bg_base)
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .font_family(FONT_MONO)
                    .text_size(px(10.5))
                    .text_color(tokens.accent_sage)
                    .child(fix.clone()),
            )
        })
        .into_any_element()
}

fn render_target_card(
    idx: usize,
    target: &ScheduleRunTarget,
    tokens: &PaletteTokens,
) -> AnyElement {
    let (status_label, status_color) = target_status_style(target.status, tokens);

    div()
        .id(("sched-target-card", idx))
        .flex()
        .flex_col()
        .p(px(11.0))
        .gap(px(7.0))
        .rounded(px(9.0))
        .bg(tokens.tint(tokens.bg_base, 0.55))
        .border_1()
        .border_color(tokens.border_subtle)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .min_w_0()
                        .child(icon("server", 12.0, tokens.text_secondary))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_primary)
                                .truncate()
                                .child(target.target_name.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .child(pill_chip(status_label, status_color, tokens))
                        .when_some(target.exit_code, |el, code| {
                            let c_color = if code == 0 {
                                tokens.status_ok
                            } else {
                                tokens.status_err
                            };
                            el.child(pill_chip(format!("exit {code}"), c_color, tokens))
                        })
                        .when(target.truncated, |el| {
                            el.child(pill_chip("truncated", tokens.ai_amber, tokens))
                        })
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.0))
                                .text_color(tokens.text_muted)
                                .child(format_run_duration(target.duration_ms)),
                        ),
                ),
        )
        .when(!target.stdout_text.is_empty(), |el| {
            el.child(output_block(
                ("sched-stdout", idx),
                "STDOUT",
                &target.stdout_text,
                tokens.text_secondary,
                tokens,
            ))
        })
        .when(!target.stderr_text.is_empty(), |el| {
            el.child(output_block(
                ("sched-stderr", idx),
                "STDERR",
                &target.stderr_text,
                tokens.status_err,
                tokens,
            ))
        })
        .into_any_element()
}

fn output_block(
    id: (&'static str, usize),
    label: &'static str,
    text: &str,
    fg: Rgba,
    tokens: &PaletteTokens,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(section_eyebrow(label, tokens))
        .child(
            div()
                .id(id)
                .max_h(px(200.0))
                .p(px(8.0))
                .rounded(px(6.0))
                .bg(tokens.bg_base)
                .border_1()
                .border_color(tokens.border_subtle)
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .text_color(fg)
                .overflow_y_scroll()
                .child(text.to_string()),
        )
        .into_any_element()
}

fn target_status_style(status: TargetRunStatus, tokens: &PaletteTokens) -> (&'static str, Rgba) {
    match status {
        TargetRunStatus::Succeeded => ("succeeded", tokens.status_ok),
        TargetRunStatus::Failed => ("failed", tokens.status_err),
        TargetRunStatus::TimedOut => ("timed_out", tokens.status_err),
        TargetRunStatus::AuthRequired => ("auth_required", tokens.ai_amber),
        TargetRunStatus::PendingChangeBlocked => ("pending_change_blocked", tokens.ai_amber),
        TargetRunStatus::ProdBlocked => ("prod_blocked", tokens.status_err),
        TargetRunStatus::DryRun => ("dry_run", tokens.accent_steel),
    }
}

fn format_run_duration(ms: Option<i64>) -> String {
    let Some(ms) = ms else {
        return "—".to_string();
    };
    if ms < 1000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        let secs = ms / 1000;
        format!("{}m {:02}s", secs / 60, secs % 60)
    }
}
