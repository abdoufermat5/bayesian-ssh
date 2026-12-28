//! Post-run AI analysis and webhook notification section for the Job Builder.

use bayesian_ssh::models::{AiAnalysisMode, WebhookPreset};
use gpui::{AnyElement, Context, div, prelude::*, px};

use super::super::state::SchedulerField;
use super::helpers::{field_row, section_box, select_chip, toggle_chip};
use crate::app::BsshWorkspace;
use crate::components::badges::ghost_button;
use crate::theme_bridge::{PaletteTokens, icon};

pub(super) fn render_notify_section(
    ws: &BsshWorkspace,
    existing_id: Option<uuid::Uuid>,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let st = &ws.scheduler;
    let mut ai_row = div().flex().flex_row().items_center().gap(px(4.0));
    for (idx, (mode, label)) in [
        (AiAnalysisMode::Off, "Off"),
        (AiAnalysisMode::OnFailure, "OnFailure"),
        (AiAnalysisMode::Always, "Always"),
    ]
    .into_iter()
    .enumerate()
    {
        ai_row = ai_row.child(
            select_chip(
                ("sched-ai-mode", idx),
                label,
                st.ai_analysis_mode == mode,
                tokens.ai_amber,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                this.scheduler.ai_analysis_mode = mode;
                cx.notify();
            })),
        );
    }
    let mut preset_row = div().flex().flex_row().items_center().gap(px(4.0));
    for (idx, (preset, label)) in [
        (WebhookPreset::GenericJson, "GenericJson"),
        (WebhookPreset::Slack, "Slack"),
        (WebhookPreset::Discord, "Discord"),
        (WebhookPreset::Ntfy, "Ntfy"),
    ]
    .into_iter()
    .enumerate()
    {
        preset_row = preset_row.child(
            select_chip(
                ("sched-wh-preset", idx),
                label,
                st.webhook_preset == preset,
                tokens.accent_sage,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                this.scheduler.webhook_preset = preset;
                cx.notify();
            })),
        );
    }

    section_box("POST-RUN AI & WEBHOOK", "globe", tokens)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child("AI Analysis:"),
                )
                .child(ai_row),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(6.0))
                .child(toggle_chip(
                    "sched-wh-en",
                    "Webhook Enabled",
                    st.notify_enabled,
                    tokens.accent_sage,
                    tokens,
                    cx,
                    |s, v| s.notify_enabled = v,
                ))
                .child(toggle_chip(
                    "sched-wh-fail",
                    "On Failure",
                    st.notify_on_failure,
                    tokens.status_err,
                    tokens,
                    cx,
                    |s, v| s.notify_on_failure = v,
                ))
                .child(toggle_chip(
                    "sched-wh-ok",
                    "On Success",
                    st.notify_on_success,
                    tokens.status_ok,
                    tokens,
                    cx,
                    |s, v| s.notify_on_success = v,
                ))
                .child(toggle_chip(
                    "sched-wh-local",
                    "Allow Localhost",
                    st.notify_allow_localhost,
                    tokens.ai_amber,
                    tokens,
                    cx,
                    |s, v| s.notify_allow_localhost = v,
                )),
        )
        .child(preset_row)
        .child(field_row(
            "sched-wh-url",
            "Webhook URL",
            &st.webhook_url_field,
            st.active_field == Some(SchedulerField::WebhookUrl),
            SchedulerField::WebhookUrl,
            Some("globe"),
            tokens,
            cx,
        ))
        .child(field_row(
            "sched-wh-bearer",
            "Bearer Token",
            &st.webhook_bearer_field,
            st.active_field == Some(SchedulerField::WebhookBearer),
            SchedulerField::WebhookBearer,
            Some("lock"),
            tokens,
            cx,
        ))
        .when_some(existing_id, |el, job_id| {
            el.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(tokens.text_muted)
                            .child(if st.existing_secret_ref.is_some() {
                                "Webhook credentials saved in vault (blank preserves)."
                            } else {
                                "No saved webhook secret yet."
                            }),
                    )
                    .child(
                        ghost_button("sched-wh-test", "Test Webhook", tokens.accent_sage, tokens)
                            .child(icon("zap", 11.5, tokens.accent_sage))
                            .on_click(cx.listener(move |this, _ev, _window, cx| {
                                this.core.test_job_webhook(job_id);
                                this.push_toast("Test webhook queued");
                                cx.notify();
                            })),
                    ),
            )
        })
        .into_any_element()
}
