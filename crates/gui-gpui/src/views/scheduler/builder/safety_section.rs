//! Safety guardrails and collapsible execution policy section for the Job Builder.

use bayesian_ssh::models::{ConcurrencyPolicy, MissedRunPolicy};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::super::state::SchedulerField;
use super::helpers::{field_row, section_box, segment_button, segment_track, switch_row};
use crate::app::BsshWorkspace;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_safety_section(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let st = &ws.scheduler;
    let hover_wash = tokens.hover_wash();

    let mut conc_track = segment_track(tokens);
    for (idx, (pol, label)) in [
        (ConcurrencyPolicy::Skip, "Skip"),
        (ConcurrencyPolicy::Queue, "Queue"),
        (ConcurrencyPolicy::CancelPrevious, "Cancel Previous"),
    ]
    .into_iter()
    .enumerate()
    {
        conc_track = conc_track.child(
            segment_button(
                ("sched-conc", idx),
                label,
                st.concurrency_policy == pol,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                this.scheduler.concurrency_policy = pol;
                cx.notify();
            })),
        );
    }

    let mut missed_track = segment_track(tokens);
    for (idx, (pol, label)) in [
        (MissedRunPolicy::Skip, "Skip"),
        (MissedRunPolicy::RunOnceOnWake, "Run Once on Wake"),
    ]
    .into_iter()
    .enumerate()
    {
        missed_track = missed_track.child(
            segment_button(
                ("sched-missed", idx),
                label,
                st.missed_run_policy == pol,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                this.scheduler.missed_run_policy = pol;
                cx.notify();
            })),
        );
    }

    let summary_pill = format!(
        "{}s timeout · {} retries",
        st.timeout_secs_field.value.trim(),
        st.max_retries_field.value.trim()
    );

    section_box("SAFETY & GUARDRAILS", "Unattended limits", "shield", tokens)
        .child(switch_row(
            "sched-allow-prod",
            "Allow production hosts",
            "Permit this job to execute on hosts tagged or flagged as production.",
            st.allow_prod,
            tokens.status_err,
            tokens,
            cx,
            |s, v| s.allow_prod = v,
        ))
        .child(switch_row(
            "sched-allow-destr",
            "Allow destructive commands",
            "Bypass built-in destructive command guardrails during unattended runs.",
            st.allow_destructive,
            tokens.ai_amber,
            tokens,
            cx,
            |s, v| s.allow_destructive = v,
        ))
        .child(
            div()
                .id("sched-advanced-exec-toggle")
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(7.0))
                .bg(tokens.tint(tokens.text_primary, 0.02))
                .border_1()
                .border_color(tokens.border_subtle)
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.scheduler.advanced_execution_open =
                        !this.scheduler.advanced_execution_open;
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(icon(
                            if st.advanced_execution_open {
                                "chevron-down"
                            } else {
                                "chevron-right"
                            },
                            12.5,
                            tokens.text_muted,
                        ))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tokens.text_secondary)
                                .child("Execution Policy, Timeout & Retries"),
                        ),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(tokens.text_muted)
                        .child(summary_pill),
                ),
        )
        .when(st.advanced_execution_open, |el| {
            el.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .p(px(10.0))
                    .rounded(px(7.5))
                    .bg(tokens.bg_base)
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(tokens.text_muted)
                                            .child("If previous run is still active"),
                                    )
                                    .child(conc_track),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(tokens.text_muted)
                                            .child("If machine was asleep"),
                                    )
                                    .child(missed_track),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(10.0))
                            .child(div().flex_1().child(field_row(
                                "sched-timeout",
                                "Timeout (seconds)",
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
                    ),
            )
        })
        .into_any_element()
}
