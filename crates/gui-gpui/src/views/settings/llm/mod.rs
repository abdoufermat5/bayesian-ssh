//! AI Synthesis LLM Provider configuration section (Ollama + real BYOK keyring/vault + env var).

mod key_section;
mod models_picker;
mod saved_profiles;

use bayesian_ssh::services::ai::synthesis::{
    ApiKeyStatus, LlmBackend, LlmProviderPreset, LlmSecretStore, inspect_api_key_spec,
    strip_secret_ref,
};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use self::key_section::{render_api_key_row, render_provider_footer};
use self::models_picker::{render_models_error_banner, render_models_picker};
use self::saved_profiles::render_saved_providers_card;
use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, pill_chip, sculpted_card, section_eyebrow};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{PaletteTokens, icon};

pub(super) fn render_llm_provider_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let hover_wash = tokens.hover_wash();
    let kind = ws.llm_provider_kind;
    let preset = LlmProviderPreset::ALL
        .get(kind)
        .copied()
        .unwrap_or(LlmProviderPreset::Offline);
    let synth_state = ws.core.ai_control.synthesis_state();
    let profiles = ws.core.ai_control.llm_profiles();
    let active_id = ws.core.ai_control.active_llm_profile_id();
    let edited_profile = ws
        .ai_assistant
        .editing_profile_id
        .as_deref()
        .and_then(|eid| profiles.iter().find(|p| p.id == eid));
    let active_label = ws.core.ai_control.llm_backend_label();
    let mode_badge = if let Some(ref lbl) = ws.ai_assistant.editing_profile_label
        && !lbl.trim().is_empty()
    {
        format!("Editing: {lbl}")
    } else {
        "New Provider".to_string()
    };
    let live_key_status = ws.current_llm_key_spec_preview().map(|spec| {
        let store = LlmSecretStore::new();
        inspect_api_key_spec(&spec, &store, !preset.is_anthropic())
    });
    let key_backend =
        edited_profile
            .map(|p| &p.backend)
            .or(ws.core.ai_control.llm_backend.as_ref());
    let has_stored_key = matches!(
        live_key_status,
        Some(ApiKeyStatus::StoredKeyring(_) | ApiKeyStatus::StoredVault(_))
    ) || key_backend.is_some_and(|b| match b {
        LlmBackend::OpenAiCompatible { api_key_env, .. }
        | LlmBackend::Anthropic { api_key_env, .. } => strip_secret_ref(api_key_env).is_some(),
        _ => false,
    });

    let mut provider_pills = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(7.0));

    for (idx, p) in LlmProviderPreset::ALL.into_iter().enumerate() {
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
                .child(p.label()),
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
                        .child(icon("cpu", 14.0, tokens.ai_amber))
                        .child(section_eyebrow(
                            "AI SYNTHESIS PROVIDER (OLLAMA / BYOK)",
                            tokens,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(pill_chip(mode_badge, tokens.accent_steel, tokens))
                        .child(pill_chip(active_label, tokens.ai_amber, tokens)),
                ),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(tokens.text_secondary)
                .child(
                    "Used for terminal error diagnosis and natural-language command synthesis after mandatory secret redaction. Pasted API keys are stored encrypted in the OS keyring (with an encrypted 0600 vault fallback) — never written to config.json.",
                ),
        )
        .child(provider_pills);

    if preset == LlmProviderPreset::Offline
        && let Some(ref sock) = ws.llm_preserve_local_mcp
    {
        card = card.child(pill_chip(
            format!("Preserving Local MCP socket: {}", sock.display()),
            tokens.accent_steel,
            tokens,
        ));
    }

    if preset != LlmProviderPreset::Offline {
        let endpoint_model_row = div()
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
                    .min_w(px(320.0))
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(tokens.text_muted)
                            .child("Endpoint URL (base URL or full chat endpoint)"),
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
                            this.llm_model_filter_focused = false;
                            this.timezone_custom_focused = false;
                            this.terminal_font_focused = false;
                            this.vault_passphrase_focused = false;
                            this.vault_secret_focused = false;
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
                    .min_w(px(200.0))
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(tokens.text_muted)
                            .child("Model Name"),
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
                                        "settings-llm-model",
                                        &ws.llm_fields[1],
                                        ws.llm_active_field == Some(1),
                                        Some("cpu"),
                                        tokens,
                                    )
                                    .on_click(cx.listener(
                                        |this, _ev, window, cx| {
                                            this.llm_active_field = Some(1);
                                            this.llm_model_filter_focused = false;
                                            this.timezone_custom_focused = false;
                                            this.terminal_font_focused = false;
                                            this.vault_passphrase_focused = false;
                                            this.vault_secret_focused = false;
                                            window.focus(&this.focus_handle, cx);
                                            cx.notify();
                                        },
                                    )),
                                ),
                            )
                            .when(!preset.is_anthropic(), |el| {
                                let label = if synth_state.models_busy {
                                    "Loading…"
                                } else {
                                    "Models"
                                };
                                el.child(
                                    ghost_button(
                                        "settings-llm-fetch-models",
                                        label,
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

        card = card.child(endpoint_model_row);

        if let Some(ref models_err) = synth_state.models_error
            && !models_err.trim().is_empty()
        {
            card = card.child(render_models_error_banner(models_err, tokens));
        }

        if !synth_state.available_models.is_empty() {
            card = card.child(render_models_picker(
                ws,
                &synth_state.available_models,
                tokens,
                cx,
            ));
        }

        if preset.needs_api_key_field() {
            card = card.child(render_api_key_row(ws, has_stored_key, tokens, cx));
        }
    }

    card = card.child(render_provider_footer(
        live_key_status,
        synth_state.test_busy,
        synth_state.last_test,
        tokens,
        cx,
    ));

    div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .gap(px(12.0))
        .child(render_saved_providers_card(
            ws,
            &profiles,
            active_id.as_deref(),
            tokens,
            cx,
        ))
        .child(card)
        .into_any_element()
}
