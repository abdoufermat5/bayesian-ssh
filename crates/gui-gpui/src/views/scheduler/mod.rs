//! Scheduled Jobs & Unattended Automation Workbench (`WorkspaceMode::Scheduler`).

mod builder;
mod history;
mod job_list;
mod state;
mod welcome;

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{icon_button, pill_chip, sculpted_card, status_dot};
use crate::components::overlays::PendingConfirmAction;
use crate::components::tooltip::text_tooltip;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub use state::SchedulerViewState;
pub use state::{dismiss_scheduler_focus, handle_scheduler_key, paste_scheduler_field};

use builder::helpers::{ghost_icon_button, primary_icon_button, tinted_icon_button};
use state::{SchedulerDetailTab, sync_selected_run_targets};

/// Renders the two-column Scheduler automation workbench.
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

    let selected_job = ws
        .scheduler
        .selected_job_id
        .and_then(|id| snap.jobs.iter().find(|v| v.job.id == id));

    let show_welcome = !ws.scheduler.creating_new && ws.scheduler.selected_job_id.is_none();

    let right_body = match ws.scheduler.detail_tab {
        SchedulerDetailTab::Overview if show_welcome => {
            welcome::render_welcome_studio(total, tokens, cx)
        }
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
                .child(job_list::render_job_list(
                    ws,
                    (total, active_count, failed_count, paused_count),
                    tokens,
                    cx,
                ))
                .child(
                    sculpted_card(tokens)
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .overflow_hidden()
                        .child(render_detail_header(
                            ws,
                            selected_job.map(|v| (v.job.id, v.job.name.clone())),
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

    let (runner_label, runner_color, runner_tip) = match snap.active_runner_ids.len() {
        0 => (
            "Runner Idle",
            tokens.text_muted,
            "Background scheduler has not reported an active tick yet",
        ),
        1 => (
            "In-App Runner",
            tokens.status_ok,
            "Jobs execute automatically while bssh is open",
        ),
        _ => (
            "Daemon Active",
            tokens.accent_sage,
            "OS timer or background daemon is running alongside bssh",
        ),
    };

    let runner_badge = div()
        .id("sched-runner-badge")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(28.0))
        .px(px(10.0))
        .rounded(px(6.0))
        .bg(tokens.tint(runner_color, 0.09))
        .border_1()
        .border_color(tokens.tint(runner_color, 0.26))
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(runner_color)
        .whitespace_nowrap()
        .tooltip(text_tooltip(runner_tip, tokens))
        .child(status_dot(runner_color, 5.5))
        .child(if snap.running_count > 0 {
            format!("{runner_label} · {} running", snap.running_count)
        } else {
            runner_label.to_string()
        });

    let summary_text = if total == 0 {
        "No jobs configured".to_string()
    } else {
        format!("{active_count} active · {paused_count} paused")
    };

    let new_job_button = if ws.scheduler.creating_new {
        ghost_icon_button(
            "sched-new-job-btn",
            "plus",
            "New Job",
            tokens.text_secondary,
            tokens,
        )
    } else {
        primary_icon_button("sched-new-job-btn", "plus", "New Job", tokens)
    };

    sculpted_card(tokens)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .px(px(14.0))
        .py(px(9.0))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .min_w_0()
                .child(icon("clock", 16.0, tokens.accent_sage))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .whitespace_nowrap()
                        .child("Scheduler"),
                )
                .child(div().w(px(1.0)).h(px(14.0)).bg(tokens.border_subtle))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(tokens.text_muted)
                        .whitespace_nowrap()
                        .child(summary_text),
                )
                .when(failed_count > 0, |el| {
                    el.child(pill_chip(
                        format!("{failed_count} failing"),
                        tokens.status_err,
                        tokens,
                    ))
                }),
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
                    ghost_icon_button(
                        "sched-os-timer-btn",
                        "settings",
                        "Install OS Timer",
                        tokens.text_secondary,
                        tokens,
                    )
                    .tooltip(text_tooltip(
                        "Install systemd/launchd timer for unattended runs when bssh is closed",
                        tokens,
                    ))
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
                    icon_button(
                        "sched-refresh-btn",
                        "refresh",
                        tokens.text_secondary,
                        tokens,
                    )
                    .tooltip(text_tooltip("Refresh jobs and run history", tokens))
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.core.refresh_scheduler();
                        if this.scheduler.detail_tab == SchedulerDetailTab::History {
                            sync_selected_run_targets(this);
                        }
                        this.push_toast("Scheduler state refreshed");
                        cx.notify();
                    })),
                )
                .child(
                    new_job_button.on_click(cx.listener(|this, _ev, _window, cx| {
                        this.scheduler.reset_builder_for_new();
                        cx.notify();
                    })),
                ),
        )
        .into_any_element()
}

fn render_detail_header(
    ws: &BsshWorkspace,
    selected_job: Option<(uuid::Uuid, String)>,
    run_count: usize,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active = ws.scheduler.detail_tab;
    let hover_wash = tokens.hover_wash();
    let config_label = if ws.scheduler.creating_new {
        "New Job Draft"
    } else if selected_job.is_some() {
        "Configuration"
    } else {
        "Overview"
    };

    let tabs = [
        (SchedulerDetailTab::Overview, "sliders", config_label, None),
        (
            SchedulerDetailTab::History,
            "terminal",
            "Run History",
            Some(run_count),
        ),
    ];

    let mut tab_strip = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .p(px(2.5))
        .rounded(px(8.0))
        .bg(tokens.bg_base)
        .border_1()
        .border_color(tokens.border_subtle);

    for (idx, (tab, icon_name, label, badge)) in tabs.into_iter().enumerate() {
        let is_active = active == tab;
        tab_strip = tab_strip.child(
            div()
                .id(("sched-detail-tab", idx))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .h(px(26.0))
                .px(px(10.0))
                .rounded(px(6.0))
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
                .when(!is_active, |el| el.hover(move |s| s.bg(hover_wash)))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.scheduler.detail_tab = tab;
                    if tab == SchedulerDetailTab::History {
                        sync_selected_run_targets(this);
                    }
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
                    el.child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(10.0))
                            .text_color(tokens.text_muted)
                            .child(format!("{count}")),
                    )
                }),
        );
    }

    let mut actions = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0();

    if let Some((job_id, job_name)) = selected_job.filter(|_| !ws.scheduler.creating_new) {
        actions = actions
            .child(
                ghost_icon_button(
                    "sched-header-dry-run",
                    "zap",
                    "Dry Run",
                    tokens.ai_amber,
                    tokens,
                )
                .tooltip(text_tooltip(
                    "Simulate target resolution and guardrails without executing",
                    tokens,
                ))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.core.trigger_scheduled_job(job_id, true);
                    this.push_toast("Dry run queued");
                    cx.notify();
                })),
            )
            .child(
                tinted_icon_button(
                    "sched-header-run-now",
                    "play",
                    "Run Now",
                    tokens.accent_sage,
                    tokens,
                )
                .tooltip(text_tooltip("Execute this job immediately", tokens))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.core.trigger_scheduled_job(job_id, false);
                    this.push_toast("Job triggered");
                    cx.notify();
                })),
            )
            .child(div().w(px(1.0)).h(px(16.0)).bg(tokens.border_subtle))
            .child(
                icon_button("sched-header-dup", "copy", tokens.text_secondary, tokens)
                    .tooltip(text_tooltip("Duplicate job as new draft", tokens))
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.scheduler.duplicate_current_as_draft();
                        cx.notify();
                    })),
            )
            .child(
                icon_button("sched-header-del", "trash", tokens.status_err, tokens)
                    .tooltip(text_tooltip("Delete scheduled job", tokens))
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.request_confirm(PendingConfirmAction::DeleteScheduledJob {
                            id: job_id,
                            name: job_name.clone(),
                        });
                        cx.notify();
                    })),
            );
    }

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .px(px(14.0))
        .py(px(8.0))
        .border_b_1()
        .border_color(tokens.border_subtle)
        .flex_shrink_0()
        .child(tab_strip)
        .child(actions)
        .into_any_element()
}
