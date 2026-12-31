//! Post-run AI diagnosis, desktop alerts, and progressive-disclosure Webhook settings.

use bayesian_ssh::models::{AiAnalysisMode, WebhookPreset};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::super::state::SchedulerField;
use super::helpers::{
    field_row, ghost_icon_button, secret_field_row, section_box, segment_button, segment_track,
    select_chip, switch_row,
};
use crate::app::BsshWorkspace;
use crate::theme_bridge::{PaletteTokens, icon};

pub(super) fn render_notify_section(
    ws: &BsshWorkspace,
    existing_id: Option<uuid::Uuid>,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let st = &ws.scheduler;

    let mut ai_track = segment_track(tokens);
    for (idx, (mode, label)) in [
        (AiAnalysisMode::Off, "Off"),
        (AiAnalysisMode::OnFailure, "On Failure"),
        (AiAnalysisMode::Always, "Always"),
    ]
    .into_iter()
    .enumerate()
    {
        ai_track = ai_track.child(
            segment_button(
                ("sched-ai-mode", idx),
                label,
                st.ai_analysis_mode == mode,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                this.scheduler.ai_analysis_mode = mode;
                cx.notify();
            })),
        );
    }

    let mut preset_track = segment_track(tokens);
    for (idx, (preset, label)) in [
        (WebhookPreset::GenericJson, "Generic JSON"),
        (WebhookPreset::Slack, "Slack"),
        (WebhookPreset::Discord, "Discord"),
        (WebhookPreset::Ntfy, "ntfy"),
    ]
    .into_iter()
    .enumerate()
    {
        preset_track = preset_track.child(
            segment_button(
                ("sched-wh-preset", idx),
                label,
                st.webhook_preset == preset,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                this.scheduler.webhook_preset = preset;
                cx.notify();
            })),
        );
    }

    section_box("AI & NOTIFICATIONS", "Post-run alerts", "globe", tokens)
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(1.5))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tokens.text_primary)
                                .child("Post-run AI diagnosis"),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(tokens.text_muted)
                                .child("Automatically analyze redacted output and suggest fixes."),
                        ),
                )
                .child(ai_track),
        )
        .child(switch_row(
            "sched-desktop-notify",
            "Desktop notifications",
            "Send native OS alerts when this job finishes.",
            st.notify_desktop,
            tokens.accent_sage,
            tokens,
            cx,
            |s, v| s.notify_desktop = v,
        ))
        .child(switch_row(
            "sched-wh-en",
            "Webhook alerts",
            "Deliver structured run summaries to Slack, Discord, ntfy, or a custom endpoint.",
            st.notify_enabled,
            tokens.accent_sage,
            tokens,
            cx,
            |s, v| s.notify_enabled = v,
        ))
        .when(st.notify_enabled, |el| {
            el.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .bg(tokens.bg_base)
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(5.0))
                                    .child(
                                        select_chip(
                                            "sched-wh-fail",
                                            if st.notify_on_failure {
                                                "✓ Notify on Failure"
                                            } else {
                                                "Notify on Failure"
                                            },
                                            st.notify_on_failure,
                                            tokens.status_err,
                                            tokens,
                                        )
                                        .on_click(cx.listener(|this, _ev, _window, cx| {
                                            this.scheduler.notify_on_failure =
                                                !this.scheduler.notify_on_failure;
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        select_chip(
                                            "sched-wh-ok",
                                            if st.notify_on_success {
                                                "✓ Notify on Success"
                                            } else {
                                                "Notify on Success"
                                            },
                                            st.notify_on_success,
                                            tokens.status_ok,
                                            tokens,
                                        )
                                        .on_click(cx.listener(|this, _ev, _window, cx| {
                                            this.scheduler.notify_on_success =
                                                !this.scheduler.notify_on_success;
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        select_chip(
                                            "sched-wh-local",
                                            if st.notify_allow_localhost {
                                                "✓ Allow Localhost"
                                            } else {
                                                "Allow Localhost"
                                            },
                                            st.notify_allow_localhost,
                                            tokens.ai_amber,
                                            tokens,
                                        )
                                        .on_click(cx.listener(|this, _ev, _window, cx| {
                                            this.scheduler.notify_allow_localhost =
                                                !this.scheduler.notify_allow_localhost;
                                            cx.notify();
                                        })),
                                    ),
                            )
                            .child(preset_track),
                    )
                    .child(field_row(
                        "sched-wh-url",
                        "Webhook Endpoint URL",
                        &st.webhook_url_field,
                        st.active_field == Some(SchedulerField::WebhookUrl),
                        SchedulerField::WebhookUrl,
                        Some("globe"),
                        tokens,
                        cx,
                    ))
                    .child(secret_field_row(
                        "sched-wh-bearer",
                        "Bearer Token (masked)",
                        &st.webhook_bearer_field,
                        st.active_field == Some(SchedulerField::WebhookBearer),
                        SchedulerField::WebhookBearer,
                        Some("lock"),
                        tokens,
                        cx,
                    ))
                    .when_some(existing_id, |inner, job_id| {
                        inner.child(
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
                                        .gap(px(5.0))
                                        .text_size(px(10.5))
                                        .text_color(tokens.text_muted)
                                        .child(icon(
                                            if st.existing_secret_ref.is_some() {
                                                "lock"
                                            } else {
                                                "alert"
                                            },
                                            11.5,
                                            if st.existing_secret_ref.is_some() {
                                                tokens.status_ok
                                            } else {
                                                tokens.text_muted
                                            },
                                        ))
                                        .child(if st.existing_secret_ref.is_some() {
                                            "Credentials stored in vault (leave blank to keep existing)."
                                        } else {
                                            "Save a webhook URL to store credentials in the vault."
                                        }),
                                )
                                .child(
                                    ghost_icon_button(
                                        "sched-wh-test",
                                        "zap",
                                        "Send Test",
                                        tokens.accent_sage,
                                        tokens,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _ev, _window, cx| {
                                            this.core.test_job_webhook(job_id);
                                            this.push_toast("Test webhook queued");
                                            cx.notify();
                                        },
                                    )),
                                ),
                        )
                    }),
            )
        })
        .into_any_element()
}
