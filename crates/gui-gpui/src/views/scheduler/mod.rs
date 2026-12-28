//! Scheduled Jobs & Unattended Automation Workbench (`WorkspaceMode::Scheduler`).

mod builder;
mod history;
mod job_list;
mod state;

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, primary_cta_button, sculpted_card, status_dot,
};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{PaletteTokens, icon};

pub use state::SchedulerViewState;
pub use state::{dismiss_scheduler_focus, handle_scheduler_key, paste_scheduler_field};

use state::{SchedulerDetailTab, SchedulerField, SchedulerFilter};

/// Renders the two-column Scheduler workbench.
pub fn render_scheduler(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let snap = &ws.core.scheduler_snapshot;
    let total = snap.jobs.len();
    let active_count = snap.jobs.iter().filter(|j| j.job.enabled).count();
    let failed_count = snap
        .jobs
        .iter()
        .filter(|j| j.last_run.as_ref().is_some_and(|r| r.status.is_failure()))
        .count();
    let paused_count = total.saturating_sub(active_count);

    let top_bar = render_top_bar(
        ws,
        (total, active_count, failed_count, paused_count),
        tokens,
        cx,
    );

    let right_body = match ws.scheduler.detail_tab {
        SchedulerDetailTab::Overview => builder::render_job_builder(ws, tokens, cx),
        SchedulerDetailTab::History => history::render_run_history(ws, tokens, cx),
    };

    let selected_run_count = ws
        .scheduler
        .selected_job_id
        .and_then(|id| snap.runs_by_job.get(&id))
        .map_or(snap.recent_runs.len(), Vec::len);

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(16.0))
        .py(px(8.0))
        .gap(px(10.0))
        .child(top_bar)
        .child(
            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_h_0()
                .w_full()
                .gap(px(10.0))
                .child(job_list::render_job_list(ws, tokens, cx))
                .child(
                    sculpted_card(tokens)
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .overflow_hidden()
                        .child(render_detail_tabs(
                            ws.scheduler.detail_tab,
                            selected_run_count,
                            tokens,
                            cx,
                        ))
                        .child(right_body),
                ),
        )
        .into_any_element()
}

fn render_top_bar(
    ws: &BsshWorkspace,
    counts: (usize, usize, usize, usize),
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let snap = &ws.core.scheduler_snapshot;
    let (total, active_count, failed_count, paused_count) = counts;

    let (runner_label, runner_color) = match snap.active_runner_ids.len() {
        0 => ("Runner Idle", tokens.text_muted),
        1 => ("In-App Active", tokens.status_ok),
        _ => ("Daemon Active", tokens.accent_sage),
    };

    let filters = [
        (SchedulerFilter::All, "All", total, tokens.accent_steel),
        (
            SchedulerFilter::Active,
            "Active",
            active_count,
            tokens.status_ok,
        ),
        (
            SchedulerFilter::Failed,
            "Failed",
            failed_count,
            tokens.status_err,
        ),
        (
            SchedulerFilter::Paused,
            "Paused",
            paused_count,
            tokens.text_muted,
        ),
    ];

    let mut filter_row = div().flex().flex_row().items_center().gap(px(4.0));
    for (filter, label, count, color) in filters {
        let is_active = ws.scheduler.filter == filter;
        filter_row = filter_row.child(
            div()
                .id(("sched-filter", filter as usize))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .h(px(28.0))
                .px(px(9.0))
                .rounded(px(6.0))
                .text_size(px(11.0))
                .font_weight(if is_active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .bg(if is_active {
                    tokens.tint(color, 0.16)
                } else {
                    tokens.tint(tokens.text_primary, 0.03)
                })
                .border_1()
                .border_color(if is_active {
                    tokens.tint(color, 0.42)
                } else {
                    tokens.border_subtle
                })
                .text_color(if is_active { color } else { tokens.text_muted })
                .whitespace_nowrap()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.scheduler.filter = filter;
                    cx.notify();
                }))
                .child(label)
                .child(format!("{count}")),
        );
    }

    let runner_badge = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .h(px(26.0))
        .px(px(8.5))
        .rounded(px(6.0))
        .bg(tokens.tint(runner_color, 0.10))
        .border_1()
        .border_color(tokens.tint(runner_color, 0.28))
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(runner_color)
        .whitespace_nowrap()
        .child(status_dot(runner_color, 5.5))
        .child(if snap.running_count > 0 {
            format!("{runner_label} · {} running", snap.running_count)
        } else {
            runner_label.to_string()
        });

    sculpted_card(tokens)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(8.0))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .flex_shrink_0()
                        .child(icon("clock", 15.0, tokens.accent_sage))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_primary)
                                .whitespace_nowrap()
                                .child("Scheduler"),
                        ),
                )
                .child(filter_row)
                .child(
                    div().w(px(220.0)).max_w(px(260.0)).child(
                        render_text_field(
                            "sched-search-input",
                            &ws.scheduler.search_field,
                            ws.scheduler.active_field == Some(SchedulerField::Search),
                            Some("search"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.scheduler.active_field = Some(SchedulerField::Search);
                            cx.notify();
                        })),
                    ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .flex_shrink_0()
                .child(runner_badge)
                .child(
                    ghost_button(
                        "sched-os-timer-btn",
                        "Install OS Timer",
                        tokens.text_secondary,
                        tokens,
                    )
                    .child(icon("settings", 12.0, tokens.text_secondary))
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        match this.core.install_os_timer(false) {
                            Ok(_) => this.push_toast("OS scheduler timer installed"),
                            Err(err) => {
                                this.push_toast(format!("Failed to install OS timer: {err}"))
                            }
                        }
                        cx.notify();
                    })),
                )
                .child(
                    ghost_button(
                        "sched-refresh-btn",
                        "Refresh",
                        tokens.text_secondary,
                        tokens,
                    )
                    .child(icon("refresh", 12.0, tokens.text_secondary))
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.core.refresh_scheduler();
                        this.push_toast("Scheduler state refreshed");
                        cx.notify();
                    })),
                )
                .child(
                    primary_cta_button("sched-new-job-btn", "New Job", tokens)
                        .child(icon("plus", 12.5, tokens.cta_fg))
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.scheduler.reset_builder_for_new();
                            cx.notify();
                        })),
                ),
        )
        .into_any_element()
}

fn render_detail_tabs(
    active: SchedulerDetailTab,
    run_count: usize,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let hover_wash = tokens.hover_wash();
    let tabs = [
        (
            SchedulerDetailTab::Overview,
            "sliders",
            "Overview / Builder",
            None,
        ),
        (
            SchedulerDetailTab::History,
            "terminal",
            "History & Logs",
            Some(run_count),
        ),
    ];

    let mut bar = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .px(px(12.0))
        .py(px(8.0))
        .border_b_1()
        .border_color(tokens.border_subtle)
        .flex_shrink_0();

    for (idx, (tab, icon_name, label, badge)) in tabs.into_iter().enumerate() {
        let is_active = active == tab;
        bar = bar.child(
            div()
                .id(("sched-detail-tab", idx))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .h(px(28.0))
                .px(px(11.0))
                .rounded(px(7.0))
                .bg(if is_active {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.text_primary, 0.0)
                })
                .border_1()
                .border_color(if is_active {
                    tokens.border_strong
                } else {
                    tokens.tint(tokens.border_subtle, 0.0)
                })
                .text_size(px(11.5))
                .font_weight(if is_active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if is_active {
                    tokens.text_primary
                } else {
                    tokens.text_secondary
                })
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.scheduler.detail_tab = tab;
                    cx.notify();
                }))
                .child(icon(
                    icon_name,
                    12.5,
                    if is_active {
                        tokens.accent_sage
                    } else {
                        tokens.text_muted
                    },
                ))
                .child(label)
                .when_some(badge, |el, count| {
                    el.child(pill_chip(format!("{count}"), tokens.text_muted, tokens))
                }),
        );
    }

    bar.into_any_element()
}
