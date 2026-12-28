//! Left-pane scrollable job list with status pills, countdowns, and quick actions.

use bayesian_ssh::models::{ActionKind, RunStatus};
use chrono::{DateTime, Utc};
use gpui::{AnyElement, Context, FontWeight, Rgba, div, prelude::*, px};

use super::state::SchedulerFilter;
use crate::app::BsshWorkspace;
use crate::components::badges::{
    icon_button, pill_chip, sculpted_card, section_eyebrow, status_dot,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

/// Renders the left-pane scrollable list of scheduled jobs.
pub(super) fn render_job_list(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let now = Utc::now();
    let query = ws.scheduler.search_field.value.trim().to_ascii_lowercase();
    let filter = ws.scheduler.filter;

    let filtered: Vec<_> = ws
        .core
        .scheduler_snapshot
        .jobs
        .iter()
        .filter(|view| match filter {
            SchedulerFilter::All => true,
            SchedulerFilter::Active => view.job.enabled,
            SchedulerFilter::Paused => !view.job.enabled,
            SchedulerFilter::Failed => view
                .last_run
                .as_ref()
                .is_some_and(|run| run.status.is_failure()),
        })
        .filter(|view| {
            query.is_empty()
                || view.job.name.to_ascii_lowercase().contains(&query)
                || view.human_schedule.to_ascii_lowercase().contains(&query)
                || action_badge_label(view.job.action.kind())
                    .to_ascii_lowercase()
                    .contains(&query)
        })
        .collect();

    let mut list = div()
        .id("sched-job-list-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(10.0))
        .gap(px(7.0))
        .overflow_y_scroll();

    if filtered.is_empty() {
        list = list.child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .py(px(36.0))
                .px(px(14.0))
                .gap(px(8.0))
                .child(icon("clock", 22.0, tokens.text_muted))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child("No matching jobs"),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(tokens.text_muted)
                        .child("Click New Job to automate checks, backups, or fleet commands."),
                ),
        );
    } else {
        for (idx, view) in filtered.into_iter().enumerate() {
            let job = &view.job;
            let job_id = job.id;
            let job_clone = job.clone();
            let is_selected =
                !ws.scheduler.creating_new && ws.scheduler.selected_job_id == Some(job_id);
            let hover_wash = tokens.hover_wash();

            let (badge_label, badge_color) = action_badge_style(job.action.kind(), tokens);
            let countdown = if !job.enabled {
                "paused".to_string()
            } else if let Some(next_at) = view.next_runs.first().copied().or(job.next_run_at) {
                format_countdown(next_at, now)
            } else {
                "no next run".to_string()
            };

            let (run_label, run_color) = match view.last_run.as_ref().map(|r| r.status) {
                Some(status) => run_status_style(status, tokens),
                None => ("never run", tokens.text_muted),
            };
            let enabled_next = !job.enabled;

            list = list.child(
                div()
                    .id(("sched-job-card", idx))
                    .flex()
                    .flex_col()
                    .p(px(11.0))
                    .gap(px(7.0))
                    .rounded(px(9.0))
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
                        this.scheduler.load_job_into_builder(&job_clone);
                        this.scheduler.selected_run_id = None;
                        this.scheduler.selected_run_targets.clear();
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
                                    .min_w_0()
                                    .child(status_dot(
                                        if job.enabled {
                                            tokens.status_ok
                                        } else {
                                            tokens.text_muted
                                        },
                                        6.0,
                                    ))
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
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(4.0))
                                    .flex_shrink_0()
                                    .child(pill_chip(badge_label, badge_color, tokens))
                                    .when(job.allow_prod, |el| {
                                        el.child(pill_chip("PROD", tokens.status_err, tokens))
                                    }),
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
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(5.0))
                                    .min_w_0()
                                    .child(icon("clock", 11.0, tokens.text_muted))
                                    .child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_size(px(10.5))
                                            .text_color(tokens.text_secondary)
                                            .truncate()
                                            .child(view.human_schedule.clone()),
                                    ),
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
                                    .whitespace_nowrap()
                                    .child(countdown),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .child(pill_chip(run_label, run_color, tokens))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .id(("sched-toggle", idx))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .h(px(24.0))
                                            .px(px(7.0))
                                            .rounded(px(5.0))
                                            .bg(tokens.tint(
                                                if job.enabled {
                                                    tokens.status_ok
                                                } else {
                                                    tokens.text_muted
                                                },
                                                0.12,
                                            ))
                                            .border_1()
                                            .border_color(tokens.tint(
                                                if job.enabled {
                                                    tokens.status_ok
                                                } else {
                                                    tokens.border_subtle
                                                },
                                                0.30,
                                            ))
                                            .text_size(px(10.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if job.enabled {
                                                tokens.status_ok
                                            } else {
                                                tokens.text_muted
                                            })
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _ev, _window, cx| {
                                                cx.stop_propagation();
                                                match this
                                                    .core
                                                    .toggle_scheduled_job(job_id, enabled_next)
                                                {
                                                    Ok(_) => this.push_toast(if enabled_next {
                                                        "Job enabled"
                                                    } else {
                                                        "Job paused"
                                                    }),
                                                    Err(err) => this.push_toast(format!(
                                                        "Toggle failed: {err}"
                                                    )),
                                                }
                                                cx.notify();
                                            }))
                                            .child(if job.enabled { "ON" } else { "OFF" }),
                                    )
                                    .child(
                                        icon_button(
                                            ("sched-dry-run", idx),
                                            "zap",
                                            tokens.ai_amber,
                                            tokens,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _ev, _window, cx| {
                                                cx.stop_propagation();
                                                this.core.trigger_scheduled_job(job_id, true);
                                                this.push_toast("Dry run queued");
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .child(
                                        icon_button(
                                            ("sched-run-now", idx),
                                            "play",
                                            tokens.accent_sage,
                                            tokens,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _ev, _window, cx| {
                                                cx.stop_propagation();
                                                this.core.trigger_scheduled_job(job_id, false);
                                                this.push_toast("Job triggered");
                                                cx.notify();
                                            }),
                                        ),
                                    ),
                            ),
                    ),
            );
        }
    }

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .w(px(336.0))
        .flex_shrink_0()
        .min_h_0()
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(14.0))
                .py(px(10.0))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .flex_shrink_0()
                .child(section_eyebrow("SCHEDULED JOBS", tokens))
                .child(pill_chip(
                    format!("{}", ws.core.scheduler_snapshot.jobs.len()),
                    tokens.text_secondary,
                    tokens,
                )),
        )
        .child(list)
        .into_any_element()
}

pub(super) fn action_badge_label(kind: ActionKind) -> &'static str {
    match kind {
        ActionKind::Snippet => "Snippet",
        ActionKind::Command => "Cmd",
        ActionKind::InventorySync => "Sync",
        ActionKind::PqcAudit => "PQC",
        ActionKind::VaultBackup => "Backup",
        ActionKind::TunnelHealth => "Tunnel",
        ActionKind::AiSummary => "AI",
    }
}

pub(super) fn action_badge_style(kind: ActionKind, tokens: &PaletteTokens) -> (&'static str, Rgba) {
    match kind {
        ActionKind::Snippet => ("Snippet", tokens.accent_sage),
        ActionKind::Command => ("Cmd", tokens.accent_steel),
        ActionKind::InventorySync => ("Sync", tokens.accent_steel),
        ActionKind::PqcAudit => ("PQC", tokens.status_ok),
        ActionKind::VaultBackup => ("Backup", tokens.ai_amber),
        ActionKind::TunnelHealth => ("Tunnel", tokens.accent_sage),
        ActionKind::AiSummary => ("AI", tokens.ai_amber),
    }
}

pub(super) fn run_status_style(status: RunStatus, tokens: &PaletteTokens) -> (&'static str, Rgba) {
    match status {
        RunStatus::Queued => ("queued", tokens.text_muted),
        RunStatus::Running => ("running", tokens.accent_steel),
        RunStatus::Succeeded => ("succeeded", tokens.status_ok),
        RunStatus::PartialFailure => ("partial", tokens.ai_amber),
        RunStatus::Failed => ("failed", tokens.status_err),
        RunStatus::TimedOut => ("timed out", tokens.status_err),
        RunStatus::Cancelled => ("cancelled", tokens.text_muted),
        RunStatus::SkippedOverlap => ("skipped", tokens.text_muted),
        RunStatus::BlockedGuardrail => ("blocked", tokens.status_err),
    }
}

pub(super) fn format_countdown(next_at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let secs = (next_at - now).num_seconds();
    if secs <= 0 {
        return "due now".to_string();
    }
    if secs < 60 {
        return format!("in {secs}s");
    }
    let mins = secs / 60;
    if mins < 60 {
        return format!("in {mins}m");
    }
    let hours = mins / 60;
    let rem_mins = mins % 60;
    if hours < 24 {
        return if rem_mins == 0 {
            format!("in {hours}h")
        } else {
            format!("in {hours}h {rem_mins}m")
        };
    }
    let days = hours / 24;
    format!("in {days}d")
}
