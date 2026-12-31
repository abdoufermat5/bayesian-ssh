//! Individual scheduled job card with left selection rail, toggle switch, and quick triggers.

use bssh_gui_core::scheduler_live::ScheduledJobView;
use chrono::{DateTime, Utc};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::super::builder::helpers::toggle_switch;
use super::super::state::{SchedulerDetailTab, sync_selected_run_targets};
use super::{action_human_label, format_countdown, run_status_style};
use crate::app::BsshWorkspace;
use crate::components::badges::{icon_button, status_dot};
use crate::components::tooltip::text_tooltip;
use crate::theme_bridge::{FONT_MONO, PaletteTokens};

/// Renders one scannable scheduled job card in the left sidebar list.
pub(super) fn render_job_card(
    idx: usize,
    view: &ScheduledJobView,
    is_selected: bool,
    now: DateTime<Utc>,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let job = &view.job;
    let job_id = job.id;
    let job_clone = job.clone();
    let hover_wash = tokens.hover_wash();

    let action_label = action_human_label(job.action.kind());
    let countdown = if !job.enabled {
        "Paused".to_string()
    } else if let Some(next_at) = view.next_runs.first().copied().or(job.next_run_at) {
        format_countdown(next_at, now)
    } else {
        "No next run".to_string()
    };

    let last_failed = view
        .last_run
        .as_ref()
        .is_some_and(|r| r.status.is_failure());
    let lead_dot_color = if !job.enabled {
        tokens.text_muted
    } else if last_failed {
        tokens.status_err
    } else {
        tokens.status_ok
    };

    let (run_label, run_color) = match view.last_run.as_ref().map(|r| r.status) {
        Some(status) => run_status_style(status, tokens),
        None => ("Never run", tokens.text_muted),
    };
    let enabled_next = !job.enabled;

    div()
        .id(("sched-job-card", idx))
        .relative()
        .flex()
        .flex_row()
        .rounded(px(8.0))
        .overflow_hidden()
        .bg(if is_selected {
            tokens.bg_elevated
        } else {
            tokens.tint(tokens.bg_base, 0.45)
        })
        .border_1()
        .border_color(if is_selected {
            tokens.border_strong
        } else {
            tokens.border_subtle
        })
        .cursor_pointer()
        .when(!is_selected, |el| el.hover(move |s| s.bg(hover_wash)))
        .on_click(cx.listener(move |this, _ev, _window, cx| {
            this.scheduler.load_job_into_builder(&job_clone);
            this.scheduler.selected_run_id = None;
            this.scheduler.selected_run_targets.clear();
            if this.scheduler.detail_tab == SchedulerDetailTab::History {
                sync_selected_run_targets(this);
            }
            cx.notify();
        }))
        .when(is_selected, |el| {
            el.child(div().w(px(2.5)).flex_shrink_0().bg(tokens.accent_sage))
        })
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .px(px(11.0))
                .py(px(9.5))
                .gap(px(5.5))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.5))
                                .min_w_0()
                                .child(status_dot(lead_dot_color, 6.0))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if job.enabled {
                                            tokens.text_primary
                                        } else {
                                            tokens.text_secondary
                                        })
                                        .truncate()
                                        .child(job.name.clone()),
                                ),
                        )
                        .child(
                            toggle_switch(
                                ("sched-toggle", idx),
                                job.enabled,
                                tokens.status_ok,
                                tokens,
                            )
                            .tooltip(text_tooltip(
                                if job.enabled {
                                    "Pause schedule"
                                } else {
                                    "Enable schedule"
                                },
                                tokens,
                            ))
                            .on_click(cx.listener(
                                move |this, _ev, _window, cx| {
                                    cx.stop_propagation();
                                    match this.core.toggle_scheduled_job(job_id, enabled_next) {
                                        Ok(_) => {
                                            if this.scheduler.editing_job_id == Some(job_id) {
                                                this.scheduler.enabled = enabled_next;
                                            }
                                            this.push_toast(if enabled_next {
                                                "Job enabled"
                                            } else {
                                                "Job paused"
                                            });
                                        }
                                        Err(err) => {
                                            this.push_toast(format!("Toggle failed: {err}"));
                                        }
                                    }
                                    cx.notify();
                                },
                            )),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(tokens.text_secondary)
                                .truncate()
                                .child(format!("{action_label} · {}", view.human_schedule)),
                        )
                        .when(job.allow_prod, |el| {
                            el.child(
                                div()
                                    .px(px(5.0))
                                    .py(px(1.5))
                                    .rounded(px(4.0))
                                    .bg(tokens.tint(tokens.status_err, 0.12))
                                    .font_family(FONT_MONO)
                                    .text_size(px(9.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(tokens.status_err)
                                    .flex_shrink_0()
                                    .child("PROD"),
                            )
                        }),
                )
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
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(4.5))
                                        .text_size(px(10.5))
                                        .text_color(run_color)
                                        .whitespace_nowrap()
                                        .child(status_dot(run_color, 4.5))
                                        .child(run_label),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(tokens.text_muted)
                                        .child("·"),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(10.0))
                                        .text_color(if job.enabled {
                                            tokens.accent_sage
                                        } else {
                                            tokens.text_muted
                                        })
                                        .truncate()
                                        .child(countdown),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(2.0))
                                .flex_shrink_0()
                                .child(
                                    icon_button(
                                        ("sched-dry-run", idx),
                                        "zap",
                                        tokens.ai_amber,
                                        tokens,
                                    )
                                    .tooltip(text_tooltip("Dry run (simulate)", tokens))
                                    .on_click(cx.listener(
                                        move |this, _ev, _window, cx| {
                                            cx.stop_propagation();
                                            this.core.trigger_scheduled_job(job_id, true);
                                            this.push_toast("Dry run queued");
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    icon_button(
                                        ("sched-run-now", idx),
                                        "play",
                                        tokens.accent_sage,
                                        tokens,
                                    )
                                    .tooltip(text_tooltip("Run now", tokens))
                                    .on_click(cx.listener(
                                        move |this, _ev, _window, cx| {
                                            cx.stop_propagation();
                                            this.core.trigger_scheduled_job(job_id, false);
                                            this.push_toast("Job triggered");
                                            cx.notify();
                                        },
                                    )),
                                ),
                        ),
                ),
        )
        .into_any_element()
}
