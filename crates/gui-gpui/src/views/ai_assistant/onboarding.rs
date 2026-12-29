//! Express 1-screen BYOK setup rendered inside the AI Assistant panel when unconfigured.

use bayesian_ssh::services::ai::synthesis::{LlmProviderPreset, LlmSecretStore, inspect_api_key_spec};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, primary_cta_button, section_eyebrow,
};
use crate::components::text_input::{render_secret_field, render_text_field};
use crate::theme_bridge::{PaletteTokens, icon};

pub(super) fn render_onboarding_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let hover_wash = tokens.hover_wash();
    let kind = ws.llm_provider_kind;
    let preset = LlmProviderPreset::ALL
        .get(kind)
        .copied()
        .unwrap_or(LlmProviderPreset::Ollama);
    let synth_state = ws.core.ai_control.synthesis_state();
    let live_key_status = ws.current_llm_key_spec_preview().map(|spec| {
        let store = LlmSecretStore::new();
        inspect_api_key_spec(&spec, &store, !preset.is_anthropic())
    });

    let mut chips = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(5.0));

    for (idx, p) in LlmProviderPreset::ALL.into_iter().enumerate() {
        if p == LlmProviderPreset::Offline {
            continue;
        }
        let selected = kind == idx;
        chips = chips.child(
            div()
                .id(("ai-onboard-provider", idx))
                .flex()
                .items_center()
                .h(px(24.0))
                .px(px(8.5))
                .rounded(px(6.0))
                .bg(if selected {
                    tokens.tint(tokens.ai_amber, 0.16)
                } else {
                    tokens.tint(tokens.bg_base, 0.65)
                })
                .border_1()
                .border_color(if selected {
                    tokens.tint(tokens.ai_amber, 0.45)
                } else {
                    tokens.border_subtle
                })
                .text_size(px(10.5))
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
                .child(p.label()),
        );
    }

    let mut body = div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .px(px(14.0))
        .py(px(14.0))
        .gap(px(11.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(7.0))
                        .child(icon("cpu", 14.0, tokens.ai_amber))
                        .child(section_eyebrow("QUICK AI SETUP (BYOK)", tokens)),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(tokens.text_secondary)
                        .child(
                            "Pick a local model server or paste an API key. Keys stay encrypted in your OS keyring / vault — never in config.json.",
                        ),
                ),
        )
        .child(chips);

    if preset != LlmProviderPreset::Offline {
        let endpoint_placeholder_label = if preset.needs_api_key_field() {
            "Endpoint URL"
        } else {
            "Local Server URL"
        };
        body = body
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(tokens.text_muted)
                            .child(endpoint_placeholder_label),
                    )
                    .child(
                        render_text_field(
                            "ai-onboard-endpoint",
                            &ws.llm_fields[0],
                            ws.ai_assistant.onboarding_active_field == Some(0),
                            Some("globe"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.ai_assistant.onboarding_active_field = Some(0);
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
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
                            .child("Model"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div().flex_1().min_w_0().child(
                                    render_text_field(
                                        "ai-onboard-model",
                                        &ws.llm_fields[1],
                                        ws.ai_assistant.onboarding_active_field == Some(1),
                                        Some("cpu"),
                                        tokens,
                                    )
                                    .on_click(cx.listener(
                                        |this, _ev, window, cx| {
                                            this.ai_assistant.onboarding_active_field = Some(1);
                                            window.focus(&this.focus_handle, cx);
                                            cx.notify();
                                        },
                                    )),
                                ),
                            )
                            .when(!preset.is_anthropic(), |el| {
                                el.child(
                                    ghost_button(
                                        "ai-onboard-fetch-models",
                                        if synth_state.models_busy {
                                            "…"
                                        } else {
                                            "Fetch Models"
                                        },
                                        tokens.text_secondary,
                                        tokens,
                                    )
                                    .on_click(cx.listener(
                                        |this, _ev, _window, cx| {
                                            this.fetch_llm_models();
                                            cx.notify();
                                        },
                                    )),
                                )
                            }),
                    ),
            );

        if let Some(ref models_err) = synth_state.models_error
            && !models_err.trim().is_empty()
        {
            body = body.child(
                div()
                    .text_size(px(10.5))
                    .text_color(tokens.status_err)
                    .child(format!("Models error: {models_err}")),
            );
        }

        if !synth_state.available_models.is_empty() {
            let active_model = ws.llm_fields[1].value.trim().to_string();
            let mut model_chips = div()
                .id("ai-onboard-models-scroll")
                .max_h(px(96.0))
                .overflow_y_scroll()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(4.0));
            for (idx, model_id) in synth_state.available_models.iter().enumerate() {
                let is_sel = model_id == &active_model;
                let chosen = model_id.clone();
                model_chips = model_chips.child(
                    div()
                        .id(("ai-onboard-model-chip", idx))
                        .px(px(6.5))
                        .py(px(2.5))
                        .rounded(px(5.0))
                        .bg(if is_sel {
                            tokens.tint(tokens.ai_amber, 0.18)
                        } else {
                            tokens.bg_base
                        })
                        .border_1()
                        .border_color(if is_sel {
                            tokens.tint(tokens.ai_amber, 0.45)
                        } else {
                            tokens.border_subtle
                        })
                        .text_size(px(10.0))
                        .text_color(if is_sel {
                            tokens.ai_amber
                        } else {
                            tokens.text_secondary
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            this.llm_fields[1].set_value(chosen.clone());
                            cx.notify();
                        }))
                        .child(model_id.clone()),
                );
            }
            body = body.child(model_chips);
        }

        if preset.needs_api_key_field() {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(tokens.text_muted)
                            .child("API Key"),
                    )
                    .child(
                        render_secret_field(
                            "ai-onboard-api-key",
                            &ws.llm_fields[2],
                            ws.ai_assistant.onboarding_active_field == Some(2),
                            Some("key"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.ai_assistant.onboarding_active_field = Some(2);
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
            );
        }
    }

    if let Some(status) = live_key_status {
        let ready = status.is_ready();
        body = body.child(pill_chip(
            status.badge_label(),
            if ready {
                tokens.status_ok
            } else {
                tokens.status_err
            },
            tokens,
        ));
    }

    if synth_state.test_busy {
        body = body.child(pill_chip("Testing connection…", tokens.ai_amber, tokens));
    } else if let Some((ok, msg)) = synth_state.last_test {
        body = body.child(pill_chip(
            msg,
            if ok {
                tokens.status_ok
            } else {
                tokens.status_err
            },
            tokens,
        ));
    }

    let body = body.child(
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(7.0))
            .pt(px(4.0))
            .child(
                primary_cta_button("ai-onboard-save-test", "Save & Test", tokens).on_click(
                    cx.listener(|this, _ev, window, cx| {
                        let current = LlmProviderPreset::ALL
                            .get(this.llm_provider_kind)
                            .copied()
                            .unwrap_or(LlmProviderPreset::Offline);
                        if current == LlmProviderPreset::Offline {
                            let ollama_idx = LlmProviderPreset::ALL
                                .iter()
                                .position(|&p| p == LlmProviderPreset::Ollama)
                                .unwrap_or(1);
                            this.select_llm_provider_kind(ollama_idx);
                        }
                        if this.save_llm_provider_settings() {
                            this.ai_assistant.onboarding_active_field = None;
                            this.ai_onboarding_forced = false;
                            this.ai_onboarding_dismissed = false;
                            this.core.ai_control.test_llm_connection_async();
                            window.focus(&this.focus_handle, cx);
                        }
                        cx.notify();
                    }),
                ),
            )
            .child(
                ghost_button(
                    "ai-onboard-continue-offline",
                    "Continue Offline (heuristics)",
                    tokens.text_muted,
                    tokens,
                )
                .on_click(cx.listener(|this, _ev, window, cx| {
                    this.ai_onboarding_dismissed = true;
                    this.ai_onboarding_forced = false;
                    this.ai_assistant.onboarding_active_field = None;
                    this.ai_assistant.composer_focused = false;
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                })),
            ),
    );

    div()
        .id("ai-onboard-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .min_w_0()
        .overflow_y_scroll()
        .child(body)
        .into_any_element()
}
