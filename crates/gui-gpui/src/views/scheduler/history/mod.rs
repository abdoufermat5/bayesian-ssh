//! Split Run History timeline and selected-run log inspector.

mod inspector;

use std::collections::HashMap;

use bayesian_ssh::models::{ScheduleRun, TriggerKind};
use gpui::{AnyElement, Context, FontWeight, Rgba, div, prelude::*, px, uniform_list};
use uuid::Uuid;

use super::job_list::run_status_style;
use crate::app::BsshWorkspace;
use crate::components::badges::{pill_chip, section_eyebrow, status_dot};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

/// Renders the split-pane chronological run timeline and selected-run log inspector.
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

    if runs.is_empty() {
        return div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .p(px(28.0))
            .gap(px(8.0))
            .child(icon("terminal", 24.0, tokens.text_muted))
            .child(
                div()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens.text_primary)
                    .child("No execution runs yet"),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(tokens.text_muted)
                    .child("Click Run Now or Dry Run to execute and inspect per-host logs and AI diagnosis."),
            )
            .into_any_element();
    }

    let job_names: HashMap<Uuid, String> = snap
        .jobs
        .iter()
        .map(|v| (v.job.id, v.job.name.clone()))
        .collect();

    let selected_run = ws
        .scheduler
        .selected_run_id
        .and_then(|id| runs.iter().find(|r| r.id == id))
        .or_else(|| runs.first());

    let run_count = runs.len();
    let selected_run_id = selected_run.map(|s| s.id);
    let selected_job_id = ws.scheduler.selected_job_id;
    let show_job_name = selected_job_id.is_none();
    let tokens_copy = *tokens;
    let job_names_for_list = job_names.clone();
    let row_h = 64.0_f32;
    let list_h = (run_count as f32 * row_h).min(224.0);

    let timeline_list = uniform_list(
        "sched-run-list",
        run_count,
        cx.processor(move |ws, range: std::ops::Range<usize>, _window, cx| {
            let snap = &ws.core.scheduler_snapshot;
            let runs_slice: &[ScheduleRun] =
                match selected_job_id.and_then(|id| snap.runs_by_job.get(&id)) {
                    Some(list) => list.as_slice(),
                    None => snap.recent_runs.as_slice(),
                };
            let hover_wash = tokens_copy.hover_wash();
            let mut out = Vec::with_capacity(range.len());
            for idx in range {
                let Some(run) = runs_slice.get(idx) else {
                    continue;
                };
                let run_id = run.id;
                let is_selected = selected_run_id == Some(run_id);
                let (status_label, status_color) = run_status_style(run.status, &tokens_copy);
                let ts = ws.core.format_dt_secs(run.started_at);
                let job_label = show_job_name.then(|| {
                    job_names_for_list
                        .get(&run.job_id)
                        .cloned()
                        .unwrap_or_else(|| "Deleted job".to_string())
                });
                let sub_line: Option<(String, Rgba)> = if let Some(err) = run.error_message.as_ref()
                {
                    Some((err.clone(), tokens_copy.status_err))
                } else if !run.summary.is_empty() {
                    Some((run.summary.clone(), tokens_copy.text_secondary))
                } else {
                    None
                };

                out.push(
                    div().h(px(row_h)).pb(px(5.0)).w_full().child(
                        div()
                            .id(("sched-run-row", idx))
                            .flex()
                            .flex_row()
                            .h_full()
                            .w_full()
                            .rounded(px(7.5))
                            .overflow_hidden()
                            .bg(if is_selected {
                                tokens_copy.bg_elevated
                            } else {
                                tokens_copy.tint(tokens_copy.bg_base, 0.45)
                            })
                            .border_1()
                            .border_color(if is_selected {
                                tokens_copy.border_strong
                            } else {
                                tokens_copy.border_subtle
                            })
                            .cursor_pointer()
                            .when(!is_selected, |el| el.hover(move |s| s.bg(hover_wash)))
                            .on_click(cx.listener(move |this, _ev, _window, cx| {
                                this.scheduler.selected_run_id = Some(run_id);
                                match this.core.load_run_targets(run_id) {
                                    Ok(targets) => {
                                        this.scheduler.selected_run_targets = targets;
                                    }
                                    Err(err) => {
                                        this.scheduler.selected_run_targets.clear();
                                        this.push_toast(format!(
                                            "Failed to load target logs: {err}"
                                        ));
                                    }
                                }
                                cx.notify();
                            }))
                            .when(is_selected, |el| {
                                el.child(
                                    div().w(px(2.5)).flex_shrink_0().bg(tokens_copy.accent_sage),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .justify_center()
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .gap(px(4.0))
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
                                                    .child(status_dot(status_color, 5.5))
                                                    .when_some(job_label, |el, name| {
                                                        el.child(
                                                            div()
                                                                .text_size(px(11.5))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(
                                                                    tokens_copy.text_primary,
                                                                )
                                                                .truncate()
                                                                .child(name),
                                                        )
                                                    })
                                                    .child(
                                                        div()
                                                            .text_size(px(11.0))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(status_color)
                                                            .whitespace_nowrap()
                                                            .child(status_label),
                                                    )
                                                    .child(
                                                        div()
                                                            .px(px(5.5))
                                                            .py(px(1.5))
                                                            .rounded(px(4.5))
                                                            .bg(tokens_copy.tint(
                                                                tokens_copy.text_primary,
                                                                0.05,
                                                            ))
                                                            .text_size(px(9.5))
                                                            .text_color(tokens_copy.text_muted)
                                                            .whitespace_nowrap()
                                                            .child(trigger_human_label(
                                                                run.trigger_kind,
                                                            )),
                                                    )
                                                    .when(run.ai_diagnosis.is_some(), |el| {
                                                        el.child(pill_chip(
                                                            "AI Diagnosis",
                                                            tokens_copy.ai_amber,
                                                            &tokens_copy,
                                                        ))
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(8.0))
                                                    .flex_shrink_0()
                                                    .font_family(FONT_MONO)
                                                    .text_size(px(10.0))
                                                    .text_color(tokens_copy.text_muted)
                                                    .child(format_run_duration(run.duration_ms))
                                                    .child(ts),
                                            ),
                                    )
                                    .when_some(sub_line, |el, (line, color)| {
                                        el.child(
                                            div()
                                                .font_family(FONT_MONO)
                                                .text_size(px(10.5))
                                                .text_color(color)
                                                .truncate()
                                                .child(line),
                                        )
                                    }),
                            ),
                    ),
                );
            }
            out
        }),
    )
    .h(px(list_h))
    .w_full()
    .flex_shrink_0();

    let timeline_pane = div()
        .flex()
        .flex_col()
        .px(px(14.0))
        .pt(px(12.0))
        .pb(px(10.0))
        .gap(px(8.0))
        .border_b_1()
        .border_color(tokens.border_subtle)
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(section_eyebrow(
                    if ws.scheduler.selected_job_id.is_some() {
                        "EXECUTION TIMELINE"
                    } else {
                        "RECENT RUNS ACROSS WORKSPACE"
                    },
                    tokens,
                ))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(tokens.text_muted)
                        .child(format!("{run_count} runs")),
                ),
        )
        .child(timeline_list);

    let run_job_name = selected_run.and_then(|run| job_names.get(&run.job_id).cloned());
    let inspector_pane =
        inspector::render_run_inspector(ws, selected_run, run_job_name, tokens, cx);

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .child(timeline_pane)
        .child(inspector_pane)
        .into_any_element()
}

pub(super) fn trigger_human_label(kind: TriggerKind) -> &'static str {
    match kind {
        TriggerKind::Scheduled => "Scheduled",
        TriggerKind::Manual => "Manual",
        TriggerKind::DryRun => "Dry Run",
        TriggerKind::WakeCatchup => "Wake Catch-Up",
        TriggerKind::Mcp => "MCP",
    }
}

pub(super) fn format_run_duration(ms: Option<i64>) -> String {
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
