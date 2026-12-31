//! Left-pane job list with embedded search, segmented status filter, and scannable cards.

mod card;

use bayesian_ssh::models::{ActionKind, RunStatus};
use chrono::{DateTime, Utc};
use gpui::{AnyElement, Context, FontWeight, Rgba, div, prelude::*, px};

use super::builder::helpers::ghost_icon_button;
use super::state::{SchedulerField, SchedulerFilter};
use crate::app::BsshWorkspace;
use crate::components::badges::{icon_button, sculpted_card, section_eyebrow};
use crate::components::text_input::render_text_field;
use crate::components::tooltip::text_tooltip;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

/// Renders the left-pane scrollable list of scheduled jobs with search & filters.
pub(super) fn render_job_list(
    ws: &BsshWorkspace,
    counts: (usize, usize, usize, usize),
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let now = Utc::now();
    let (total, active_count, failed_count, paused_count) = counts;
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
                || action_human_label(view.job.action.kind())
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
        .gap(px(6.0))
        .overflow_y_scroll();

    if filtered.is_empty() {
        let has_filters = !query.is_empty() || filter != SchedulerFilter::All;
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
                        .child(if has_filters {
                            "No matching jobs"
                        } else {
                            "No scheduled jobs yet"
                        }),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(tokens.text_muted)
                        .child(if has_filters {
                            "Try a different search term or reset the filter."
                        } else {
                            "Pick a starter template or click New Job to begin."
                        }),
                )
                .when(has_filters, |el| {
                    el.child(
                        ghost_icon_button(
                            "sched-clear-filters",
                            "x",
                            "Clear Filters",
                            tokens.text_secondary,
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.scheduler.filter = SchedulerFilter::All;
                            this.scheduler.search_field.clear();
                            cx.notify();
                        })),
                    )
                }),
        );
    } else {
        for (idx, view) in filtered.into_iter().enumerate() {
            let is_selected =
                !ws.scheduler.creating_new && ws.scheduler.selected_job_id == Some(view.job.id);
            list = list.child(card::render_job_card(
                idx,
                view,
                is_selected,
                now,
                tokens,
                cx,
            ));
        }
    }

    let filter_bar = render_filter_strip(
        filter,
        (total, active_count, failed_count, paused_count),
        tokens,
        cx,
    );

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .w(px(324.0))
        .flex_shrink_0()
        .min_h_0()
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .px(px(12.0))
                .py(px(10.0))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .flex_shrink_0()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(section_eyebrow("SCHEDULED JOBS", tokens))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.5))
                                .text_color(tokens.text_muted)
                                .child(format!("{total}")),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            div().flex_1().min_w_0().child(
                                render_text_field(
                                    "sched-search-input",
                                    &ws.scheduler.search_field,
                                    ws.scheduler.active_field == Some(SchedulerField::Search),
                                    Some("search"),
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    |this, _ev, _window, cx| {
                                        this.scheduler.active_field = Some(SchedulerField::Search);
                                        cx.notify();
                                    },
                                )),
                            ),
                        )
                        .when(!query.is_empty(), |el| {
                            el.child(
                                icon_button("sched-search-clear", "x", tokens.text_muted, tokens)
                                    .tooltip(text_tooltip("Clear search", tokens))
                                    .on_click(cx.listener(|this, _ev, _window, cx| {
                                        this.scheduler.search_field.clear();
                                        cx.notify();
                                    })),
                            )
                        }),
                )
                .child(filter_bar),
        )
        .child(list)
        .into_any_element()
}

fn render_filter_strip(
    active_filter: SchedulerFilter,
    counts: (usize, usize, usize, usize),
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let (total, active_count, failed_count, paused_count) = counts;
    let hover_wash = tokens.hover_wash();
    let items = [
        (SchedulerFilter::All, "All", total, tokens.text_primary),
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
            tokens.text_secondary,
        ),
    ];

    let mut strip = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(7.0))
        .bg(tokens.bg_base)
        .border_1()
        .border_color(tokens.border_subtle);

    for (filter, label, count, accent) in items {
        let is_active = active_filter == filter;
        strip = strip.child(
            div()
                .id(("sched-filter", filter as usize))
                .flex()
                .flex_row()
                .items_center()
                .justify_center()
                .flex_1()
                .gap(px(4.0))
                .h(px(24.0))
                .px(px(6.0))
                .rounded(px(5.0))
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
                .text_size(px(10.5))
                .font_weight(if is_active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if is_active { accent } else { tokens.text_muted })
                .whitespace_nowrap()
                .cursor_pointer()
                .when(!is_active, |el| el.hover(move |s| s.bg(hover_wash)))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.scheduler.filter = filter;
                    cx.notify();
                }))
                .child(label)
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(9.5))
                        .text_color(if is_active { accent } else { tokens.text_muted })
                        .child(format!("{count}")),
                ),
        );
    }

    strip.into_any_element()
}

pub(super) fn action_human_label(kind: ActionKind) -> &'static str {
    match kind {
        ActionKind::Snippet => "Saved Snippet",
        ActionKind::Command => "Shell Command",
        ActionKind::InventorySync => "Inventory Sync",
        ActionKind::PqcAudit => "PQC Audit",
        ActionKind::VaultBackup => "Vault Backup",
        ActionKind::TunnelHealth => "Tunnel Health",
        ActionKind::AiSummary => "AI Digest",
    }
}

pub(super) fn run_status_style(status: RunStatus, tokens: &PaletteTokens) -> (&'static str, Rgba) {
    match status {
        RunStatus::Queued => ("Queued", tokens.text_muted),
        RunStatus::Running => ("Running", tokens.accent_steel),
        RunStatus::Succeeded => ("Succeeded", tokens.status_ok),
        RunStatus::PartialFailure => ("Partial Failure", tokens.ai_amber),
        RunStatus::Failed => ("Failed", tokens.status_err),
        RunStatus::TimedOut => ("Timed Out", tokens.status_err),
        RunStatus::Cancelled => ("Cancelled", tokens.text_muted),
        RunStatus::SkippedOverlap => ("Skipped", tokens.text_muted),
        RunStatus::BlockedGuardrail => ("Blocked", tokens.status_err),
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
