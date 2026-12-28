//! Schedule, live preview, and safety execution sections for the Job Builder.

use bayesian_ssh::models::{
    ConcurrencyPolicy, MissedRunPolicy, ScheduleKind, SchedulePreset, ScheduleTimezone,
};
use bayesian_ssh::services::scheduler::cron::{describe_human, next_runs};
use chrono::{Local, Utc};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::super::state::SchedulerField;
use super::helpers::{field_row, section_box, select_chip, toggle_chip};
use crate::app::BsshWorkspace;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

const PRESETS: [(SchedulePreset, &str); 6] = [
    (SchedulePreset::Every5m, "5m"),
    (SchedulePreset::Every15m, "15m"),
    (SchedulePreset::Every30m, "30m"),
    (SchedulePreset::Hourly, "1h"),
    (SchedulePreset::Daily0200, "Daily"),
    (SchedulePreset::WeeklySun, "Weekly"),
];

pub(super) fn render_schedule_section(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let st = &ws.scheduler;
    let kinds = [
        (ScheduleKind::Cron, "Cron"),
        (ScheduleKind::Preset, "Preset"),
        (ScheduleKind::Once, "Once"),
    ];
    let mut kind_row = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0));
    let mut kind_chips = div().flex().flex_row().items_center().gap(px(4.0));
    for (idx, (kind, label)) in kinds.into_iter().enumerate() {
        kind_chips = kind_chips.child(
            select_chip(
                ("sched-kind", idx),
                label,
                st.schedule_kind == kind,
                tokens.accent_sage,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                this.scheduler.schedule_kind = kind;
                cx.notify();
            })),
        );
    }
    let mut tz_chips = div().flex().flex_row().items_center().gap(px(4.0));
    for (idx, (tz, label)) in [
        (ScheduleTimezone::Local, "Local"),
        (ScheduleTimezone::Utc, "UTC"),
    ]
    .into_iter()
    .enumerate()
    {
        tz_chips = tz_chips.child(
            select_chip(
                ("sched-tz", idx),
                label,
                st.timezone == tz,
                tokens.accent_steel,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                this.scheduler.timezone = tz;
                cx.notify();
            })),
        );
    }
    kind_row = kind_row.child(kind_chips).child(tz_chips);

    let mut preset_row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(4.0));
    for (idx, (preset, label)) in PRESETS.into_iter().enumerate() {
        let active = st.schedule_kind == ScheduleKind::Preset
            && st.schedule_expr_field.value.trim() == preset.as_str();
        preset_row = preset_row.child(
            select_chip(
                ("sched-preset", idx),
                label,
                active,
                tokens.accent_sage,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                this.scheduler.apply_preset(preset);
                cx.notify();
            })),
        );
    }

    let expr = st.schedule_expr_field.value.trim();
    let human = describe_human(st.schedule_kind, expr, st.timezone);
    let preview = match next_runs(st.schedule_kind, expr, st.timezone, Utc::now(), 5) {
        Ok(runs) => {
            let mut list = div().flex().flex_col().gap(px(2.0));
            list = list.child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(tokens.accent_sage)
                    .child(human),
            );
            for ts in runs {
                let formatted = if st.timezone == ScheduleTimezone::Utc {
                    ts.format("%Y-%m-%d %H:%M UTC").to_string()
                } else {
                    ts.with_timezone(&Local)
                        .format("%Y-%m-%d %H:%M %Z")
                        .to_string()
                };
                list = list.child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .text_color(tokens.text_secondary)
                        .child(format!("• {formatted}")),
                );
            }
            list
        }
        Err(err) => div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .text_size(px(11.0))
            .text_color(tokens.status_err)
            .child(icon("alert", 12.0, tokens.status_err))
            .child(format!("Invalid schedule: {err}")),
    };

    section_box("SCHEDULE & LIVE PREVIEW", "clock", tokens)
        .child(kind_row)
        .child(preset_row)
        .child(field_row(
            "sched-expr",
            "Expression",
            &st.schedule_expr_field,
            st.active_field == Some(SchedulerField::ScheduleExpr),
            SchedulerField::ScheduleExpr,
            Some("clock"),
            tokens,
            cx,
        ))
        .child(
            div()
                .p(px(9.0))
                .rounded(px(7.0))
                .bg(tokens.bg_base)
                .border_1()
                .border_color(tokens.border_subtle)
                .child(preview),
        )
        .into_any_element()
}

pub(super) fn render_safety_section(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let st = &ws.scheduler;
    let mut conc = div().flex().flex_row().items_center().gap(px(4.0));
    for (idx, (pol, label)) in [
        (ConcurrencyPolicy::Skip, "Skip"),
        (ConcurrencyPolicy::Queue, "Queue"),
        (ConcurrencyPolicy::CancelPrevious, "CancelPrev"),
    ]
    .into_iter()
    .enumerate()
    {
        conc = conc.child(
            select_chip(
                ("sched-conc", idx),
                label,
                st.concurrency_policy == pol,
                tokens.accent_steel,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                this.scheduler.concurrency_policy = pol;
                cx.notify();
            })),
        );
    }
    let mut missed = div().flex().flex_row().items_center().gap(px(4.0));
    for (idx, (pol, label)) in [
        (MissedRunPolicy::Skip, "Skip"),
        (MissedRunPolicy::RunOnceOnWake, "RunOnceOnWake"),
    ]
    .into_iter()
    .enumerate()
    {
        missed = missed.child(
            select_chip(
                ("sched-missed", idx),
                label,
                st.missed_run_policy == pol,
                tokens.accent_steel,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                this.scheduler.missed_run_policy = pol;
                cx.notify();
            })),
        );
    }

    section_box("SAFETY & EXECUTION", "shield", tokens)
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(6.0))
                .child(toggle_chip(
                    "sched-allow-prod",
                    "Allow Prod",
                    st.allow_prod,
                    tokens.status_err,
                    tokens,
                    cx,
                    |s, v| s.allow_prod = v,
                ))
                .child(toggle_chip(
                    "sched-allow-destr",
                    "Allow Destructive",
                    st.allow_destructive,
                    tokens.ai_amber,
                    tokens,
                    cx,
                    |s, v| s.allow_destructive = v,
                )),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(tokens.text_muted)
                                .child("Concurrency:"),
                        )
                        .child(conc),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(tokens.text_muted)
                                .child("Missed:"),
                        )
                        .child(missed),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(10.0))
                .child(div().flex_1().child(field_row(
                    "sched-timeout",
                    "Timeout (s)",
                    &st.timeout_secs_field,
                    st.active_field == Some(SchedulerField::TimeoutSecs),
                    SchedulerField::TimeoutSecs,
                    None,
                    tokens,
                    cx,
                )))
                .child(div().flex_1().child(field_row(
                    "sched-retries",
                    "Max Retries",
                    &st.max_retries_field,
                    st.active_field == Some(SchedulerField::MaxRetries),
                    SchedulerField::MaxRetries,
                    None,
                    tokens,
                    cx,
                ))),
        )
        .into_any_element()
}
