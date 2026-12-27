//! AI Synthesis LLM Provider configuration section (local Ollama / BYOK env vars).

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, primary_cta_button, sculpted_card, section_eyebrow,
};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{PaletteTokens, icon};

pub(super) fn render_llm_provider_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let hover_wash = tokens.hover_wash();
    let kind = ws.llm_provider_kind;
    let synth_state = ws.core.ai_control.synthesis_state();
    let active_label = ws.core.ai_control.llm_backend_label();
    let env_status = ws.core.ai_control.llm_env_var_status();

    let mut provider_pills = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.0));

    for (idx, label) in [
        "Offline Heuristics",
        "Ollama (Local)",
        "OpenAI-Compatible",
        "Anthropic Claude",
    ]
    .into_iter()
    .enumerate()
    {
        let selected = kind == idx;
        provider_pills = provider_pills.child(
            div()
                .id(("settings-llm-provider", idx))
                .flex()
                .items_center()
                .h(px(28.0))
                .px(px(11.0))
                .rounded(px(7.0))
                .bg(if selected {
                    tokens.tint(tokens.ai_amber, 0.16)
                } else {
                    tokens.tint(tokens.bg_base, 0.55)
                })
                .border_1()
                .border_color(if selected {
                    tokens.tint(tokens.ai_amber, 0.45)
                } else {
                    tokens.border_subtle
                })
                .text_size(px(11.5))
                .font_weight(if selected {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if selected {
                    tokens.ai_amber
                } else {
                    tokens.text_secondary
                })
                .cursor_pointer()
                .hover(move |s| if selected { s } else { s.bg(hover_wash) })
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.select_llm_provider_kind(idx);
                    cx.notify();
                }))
                .child(label),
        );
    }

    let mut card = sculpted_card(tokens)
        .flex()
        .flex_col()
        .p(px(18.0))
        .gap(px(12.0))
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
                        .items_center()
                        .gap(px(8.0))
                        .child(icon("sparkles", 14.0, tokens.ai_amber))
                        .child(section_eyebrow(
                            "AI SYNTHESIS PROVIDER (LOCAL OLLAMA / BYOK)",
                            tokens,
                        )),
                )
                .child(pill_chip(active_label, tokens.ai_amber, tokens)),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(tokens.text_secondary)
                .child(
                    "Used for terminal error diagnosis and natural-language command synthesis after mandatory secret redaction. API keys are referenced strictly by environment variable name — never stored on disk.",
                ),
        )
        .child(provider_pills);

    if kind > 0 {
        let mut inputs = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(10.0))
            .w_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(220.0))
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(tokens.text_muted)
                            .child("Endpoint URL"),
                    )
                    .child(
                        render_text_field(
                            "settings-llm-endpoint",
                            &ws.llm_fields[0],
                            ws.llm_active_field == Some(0),
                            Some("globe"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.llm_active_field = Some(0);
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(180.0))
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(tokens.text_muted)
                            .child("Model Name"),
                    )
                    .child(
                        render_text_field(
                            "settings-llm-model",
                            &ws.llm_fields[1],
                            ws.llm_active_field == Some(1),
                            Some("sparkles"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.llm_active_field = Some(1);
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
            );

        if kind >= 2 {
            inputs = inputs.child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(210.0))
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(tokens.text_muted)
                            .child("API Key Env Var (name only)"),
                    )
                    .child(
                        render_text_field(
                            "settings-llm-env",
                            &ws.llm_fields[2],
                            ws.llm_active_field == Some(2),
                            Some("key"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.llm_active_field = Some(2);
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
            );
        }

        card = card.child(inputs);
    }

    let mut footer_left = div().flex().flex_row().items_center().gap(px(8.0));
    if let Some((var_name, present)) = env_status {
        footer_left = footer_left.child(pill_chip(
            if present {
                format!("${var_name}: SET")
            } else {
                format!("${var_name}: MISSING")
            },
            if present {
                tokens.status_ok
            } else {
                tokens.status_err
            },
            tokens,
        ));
    }
    if synth_state.test_busy {
        footer_left = footer_left.child(pill_chip("Testing connection…", tokens.ai_amber, tokens));
    } else if let Some((ok, msg)) = synth_state.last_test {
        footer_left = footer_left.child(pill_chip(
            msg,
            if ok {
                tokens.status_ok
            } else {
                tokens.status_err
            },
            tokens,
        ));
    }

    card = card.child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .pt(px(6.0))
            .border_t_1()
            .border_color(tokens.border_subtle)
            .child(footer_left)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        ghost_button(
                            "settings-llm-test-btn",
                            "Test Connection",
                            tokens.text_primary,
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.save_llm_provider_settings();
                            this.core.ai_control.test_llm_connection_async();
                            cx.notify();
                        })),
                    )
                    .child(
                        primary_cta_button("settings-llm-save-btn", "Save Provider", tokens)
                            .on_click(cx.listener(|this, _ev, _window, cx| {
                                this.save_llm_provider_settings();
                                this.llm_active_field = None;
                                cx.notify();
                            })),
                    ),
            ),
    );

    card.into_any_element()
}
