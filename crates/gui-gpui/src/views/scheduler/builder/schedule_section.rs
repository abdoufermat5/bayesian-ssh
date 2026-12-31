//! Mode-aware Schedule builder with quick preset cards, cron/once helpers, and live preview.

use bayesian_ssh::models::{ScheduleKind, SchedulePreset, ScheduleTimezone};
use bayesian_ssh::services::scheduler::cron::{describe_human, next_runs};
use chrono::{Local, Utc};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::super::job_list::format_countdown;
use super::super::state::SchedulerField;
use super::helpers::{field_row, section_box, segment_button, segment_track, select_chip};
use crate::app::BsshWorkspace;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

const PRESET_CARDS: [(SchedulePreset, &str, &str); 6] = [
    (SchedulePreset::Every5m, "Every 5 min", "*/5 * * * *"),
    (SchedulePreset::Every15m, "Every 15 min", "*/15 * * * *"),
    (SchedulePreset::Every30m, "Every 30 min", "*/30 * * * *"),
    (SchedulePreset::Hourly, "Hourly", "0 * * * *"),
    (SchedulePreset::Daily0200, "Daily · 02:00", "0 2 * * *"),
    (SchedulePreset::WeeklySun, "Weekly · Sun", "0 3 * * 0"),
];

const CRON_EXAMPLES: [(&str, &str); 4] = [
    ("Every 10m", "*/10 * * * *"),
    ("Weekdays 09:00", "0 9 * * 1-5"),
    ("Midnight", "0 0 * * *"),
    ("1st of Month", "0 3 1 * *"),
];

const ONCE_OFFSETS: [(&str, &str); 4] = [
    ("In 5 min", "+5m"),
    ("In 15 min", "+15m"),
    ("In 1 hour", "+1h"),
    ("In 24 hours", "+24h"),
];

pub(super) fn render_schedule_section(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let st = &ws.scheduler;
    let hover_wash = tokens.hover_wash();

    let mut kind_track = segment_track(tokens);
    for (idx, (kind, label)) in [
        (ScheduleKind::Preset, "Quick Preset"),
        (ScheduleKind::Cron, "Cron Expression"),
        (ScheduleKind::Once, "One-Time"),
    ]
    .into_iter()
    .enumerate()
    {
        kind_track = kind_track.child(
            segment_button(("sched-kind", idx), label, st.schedule_kind == kind, tokens).on_click(
                cx.listener(move |this, _ev, _window, cx| {
                    this.scheduler.set_schedule_kind(kind);
                    cx.notify();
                }),
            ),
        );
    }

    let mut tz_track = segment_track(tokens);
    for (idx, (tz, label)) in [
        (ScheduleTimezone::Local, "Local Time"),
        (ScheduleTimezone::Utc, "UTC"),
    ]
    .into_iter()
    .enumerate()
    {
        tz_track = tz_track.child(
            segment_button(("sched-tz", idx), label, st.timezone == tz, tokens).on_click(
                cx.listener(move |this, _ev, _window, cx| {
                    this.scheduler.timezone = tz;
                    cx.notify();
                }),
            ),
        );
    }

    let mode_controls: AnyElement = match st.schedule_kind {
        ScheduleKind::Preset => {
            let mut grid = div().flex().flex_row().flex_wrap().gap(px(6.0));
            for (idx, (preset, label, cron_hint)) in PRESET_CARDS.into_iter().enumerate() {
                let active = SchedulePreset::parse(&st.schedule_expr_field.value) == Some(preset);
                grid = grid.child(
                    div()
                        .id(("sched-preset-card", idx))
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(116.0))
                        .px(px(10.0))
                        .py(px(7.0))
                        .gap(px(2.0))
                        .rounded(px(7.0))
                        .bg(if active {
                            tokens.tint(tokens.accent_sage, 0.14)
                        } else {
                            tokens.tint(tokens.text_primary, 0.025)
                        })
                        .border_1()
                        .border_color(if active {
                            tokens.tint(tokens.accent_sage, 0.48)
                        } else {
                            tokens.border_subtle
                        })
                        .cursor_pointer()
                        .when(!active, |el| el.hover(move |s| s.bg(hover_wash)))
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            this.scheduler.apply_preset(preset);
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(if active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if active {
                                    tokens.text_primary
                                } else {
                                    tokens.text_secondary
                                })
                                .child(label),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(9.5))
                                .text_color(if active {
                                    tokens.accent_sage
                                } else {
                                    tokens.text_muted
                                })
                                .child(cron_hint),
                        ),
                );
            }
            grid.into_any_element()
        }
        ScheduleKind::Cron => {
            let mut examples = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(5.0));
            for (idx, (label, expr)) in CRON_EXAMPLES.into_iter().enumerate() {
                let active = st.schedule_expr_field.value.trim() == expr;
                examples = examples.child(
                    select_chip(
                        ("sched-cron-ex", idx),
                        label,
                        active,
                        tokens.accent_steel,
                        tokens,
                    )
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.scheduler.schedule_expr_field.set_value(expr);
                        this.scheduler.form_error = None;
                        cx.notify();
                    })),
                );
            }
            div()
                .flex()
                .flex_col()
                .gap(px(7.0))
                .child(field_row(
                    "sched-expr",
                    "5-Field Cron Expression (min hour dom month dow)",
                    &st.schedule_expr_field,
                    st.active_field == Some(SchedulerField::ScheduleExpr),
                    SchedulerField::ScheduleExpr,
                    Some("clock"),
                    tokens,
                    cx,
                ))
                .child(examples)
                .into_any_element()
        }
        ScheduleKind::Once => {
            let mut offsets = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(5.0));
            for (idx, (label, offset)) in ONCE_OFFSETS.into_iter().enumerate() {
                let active = st.schedule_expr_field.value.trim() == offset;
                offsets = offsets.child(
                    select_chip(
                        ("sched-once-off", idx),
                        label,
                        active,
                        tokens.accent_sage,
                        tokens,
                    )
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.scheduler.schedule_expr_field.set_value(offset);
                        this.scheduler.form_error = None;
                        cx.notify();
                    })),
                );
            }
            div()
                .flex()
                .flex_col()
                .gap(px(7.0))
                .child(field_row(
                    "sched-expr",
                    "Run At (relative like +15m, +2h or ISO-8601 timestamp)",
                    &st.schedule_expr_field,
                    st.active_field == Some(SchedulerField::ScheduleExpr),
                    SchedulerField::ScheduleExpr,
                    Some("clock"),
                    tokens,
                    cx,
                ))
                .child(offsets)
                .into_any_element()
        }
    };

    let now = Utc::now();
    let expr = st.schedule_expr_field.value.trim();
    let human = describe_human(st.schedule_kind, expr, st.timezone);
    let preview = match next_runs(st.schedule_kind, expr, st.timezone, now, 5) {
        Ok(runs) => {
            let next_countdown = runs.first().map(|ts| format_countdown(*ts, now));
            let mut times = div().flex().flex_row().flex_wrap().gap(px(6.0));
            for ts in runs {
                let formatted = if st.timezone == ScheduleTimezone::Utc {
                    ts.format("%b %d · %H:%M UTC").to_string()
                } else {
                    ts.with_timezone(&Local).format("%b %d · %H:%M").to_string()
                };
                times = times.child(
                    div()
                        .px(px(7.0))
                        .py(px(3.0))
                        .rounded(px(5.0))
                        .bg(tokens.tint(tokens.text_primary, 0.035))
                        .border_1()
                        .border_color(tokens.border_subtle)
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(tokens.text_secondary)
                        .child(formatted),
                );
            }

            div()
                .flex()
                .flex_col()
                .gap(px(7.0))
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
                                .gap(px(6.0))
                                .child(icon("check", 12.5, tokens.status_ok))
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(tokens.text_primary)
                                        .child(human),
                                ),
                        )
                        .when_some(next_countdown, |el, cd| {
                            el.child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.5))
                                    .text_color(tokens.accent_sage)
                                    .whitespace_nowrap()
                                    .child(format!("Next: {cd}")),
                            )
                        }),
                )
                .child(times)
        }
        Err(err) => div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .text_size(px(11.0))
            .text_color(tokens.status_err)
            .child(icon("alert", 13.0, tokens.status_err))
            .child(format!("Invalid schedule: {err}")),
    };

    section_box("SCHEDULE", "When should it run?", "clock", tokens)
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(kind_track)
                .child(tz_track),
        )
        .child(mode_controls)
        .child(
            div()
                .p(px(10.0))
                .rounded(px(7.5))
                .bg(tokens.bg_base)
                .border_1()
                .border_color(tokens.border_subtle)
                .child(preview),
        )
        .into_any_element()
}
