//! Saved LLM provider profile list card in Settings -> AI & LLM.

use bayesian_ssh::services::ai::synthesis::{LlmBackend, LlmProfile, LlmProviderPreset};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, sculpted_card, section_eyebrow, status_dot,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

fn llm_backend_preset_endpoint_model(backend: &LlmBackend) -> (LlmProviderPreset, String, String) {
    match backend {
        LlmBackend::Ollama { endpoint, model } => {
            (LlmProviderPreset::Ollama, endpoint.clone(), model.clone())
        }
        LlmBackend::Anthropic {
            endpoint, model, ..
        } => (
            LlmProviderPreset::Anthropic,
            endpoint.clone(),
            model.clone(),
        ),
        LlmBackend::OpenAiCompatible {
            endpoint, model, ..
        } => (
            LlmProviderPreset::infer_from_endpoint(endpoint, false),
            endpoint.clone(),
            model.clone(),
        ),
        LlmBackend::LocalMcp { socket_path } => (
            LlmProviderPreset::Offline,
            socket_path.display().to_string(),
            String::new(),
        ),
    }
}

fn short_endpoint_snippet(endpoint: &str) -> String {
    let trimmed = endpoint
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/');
    let host_part = trimmed.split('/').next().unwrap_or(trimmed);
    if host_part.is_empty() {
        trimmed.to_string()
    } else {
        host_part.to_string()
    }
}

pub(super) fn render_saved_providers_card(
    ws: &BsshWorkspace,
    profiles: &[LlmProfile],
    active_id: Option<&str>,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let editing_id = ws.ai_assistant.editing_profile_id.as_deref();
    let mut card = sculpted_card(tokens)
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .p(px(18.0))
        .gap(px(10.0))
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
                        .gap(px(8.0))
                        .child(icon("server", 14.0, tokens.ai_amber))
                        .child(section_eyebrow("SAVED PROVIDERS", tokens))
                        .child(pill_chip(
                            format!("{} saved", profiles.len()),
                            tokens.text_muted,
                            tokens,
                        )),
                )
                .child(
                    ghost_button(
                        "settings-llm-new-provider",
                        "+ New Provider",
                        tokens.ai_amber,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.start_new_llm_provider();
                        cx.notify();
                    })),
                ),
        );

    if profiles.is_empty() {
        card = card.child(
            div()
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(7.0))
                .bg(tokens.tint(tokens.bg_base, 0.45))
                .border_1()
                .border_color(tokens.border_subtle)
                .text_size(px(11.0))
                .text_color(tokens.text_muted)
                .child(
                    "No saved providers yet. Configure a provider below and click Save Provider to add it to your multi-provider list.",
                ),
        );
        return card.into_any_element();
    }

    let mut list = div().flex().flex_col().w_full().min_w_0().gap(px(6.0));
    for (idx, profile) in profiles.iter().enumerate() {
        let is_active = active_id == Some(profile.id.as_str());
        let is_editing = editing_id == Some(profile.id.as_str());
        let (preset, endpoint, model) = llm_backend_preset_endpoint_model(&profile.backend);
        let provider_model = if model.trim().is_empty() {
            preset.label().to_string()
        } else {
            format!("{} · {model}", preset.label())
        };
        let ep_snippet = short_endpoint_snippet(&endpoint);
        let pid_activate = profile.id.clone();
        let pid_edit = profile.id.clone();
        let pid_delete = profile.id.clone();

        list = list.child(
            div()
                .id(("settings-llm-saved-row", idx))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .w_full()
                .min_w_0()
                .gap(px(10.0))
                .px(px(11.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(if is_active {
                    tokens.tint(tokens.ai_amber, 0.08)
                } else {
                    tokens.tint(tokens.bg_base, 0.45)
                })
                .border_1()
                .border_color(if is_editing {
                    tokens.tint(tokens.accent_steel, 0.50)
                } else if is_active {
                    tokens.tint(tokens.ai_amber, 0.36)
                } else {
                    tokens.border_subtle
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .flex_1()
                        .gap(px(2.5))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .min_w_0()
                                .child(status_dot(
                                    if is_active {
                                        tokens.ai_amber
                                    } else {
                                        tokens.text_muted
                                    },
                                    6.0,
                                ))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_primary)
                                        .child(profile.label.clone()),
                                )
                                .child(pill_chip(
                                    provider_model,
                                    if is_active {
                                        tokens.ai_amber
                                    } else {
                                        tokens.text_secondary
                                    },
                                    tokens,
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .min_w_0()
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(FONT_MONO)
                                        .text_size(px(10.0))
                                        .text_color(tokens.text_muted)
                                        .child(ep_snippet),
                                )
                                .when(!profile.models.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .flex_shrink_0()
                                            .font_family(FONT_MONO)
                                            .text_size(px(9.5))
                                            .text_color(tokens.text_muted)
                                            .child(format!("{} models", profile.models.len())),
                                    )
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .flex_shrink_0()
                        .child(if is_active {
                            pill_chip("Active", tokens.ai_amber, tokens).into_any_element()
                        } else {
                            ghost_button(
                                ("settings-llm-activate", idx),
                                "Activate",
                                tokens.status_ok,
                                tokens,
                            )
                            .on_click(cx.listener(move |this, _ev, _window, cx| {
                                this.activate_llm_profile(&pid_activate);
                                cx.notify();
                            }))
                            .into_any_element()
                        })
                        .child(
                            ghost_button(
                                ("settings-llm-edit", idx),
                                if is_editing { "Editing" } else { "Edit" },
                                if is_editing {
                                    tokens.accent_steel
                                } else {
                                    tokens.text_secondary
                                },
                                tokens,
                            )
                            .on_click(cx.listener(
                                move |this, _ev, _window, cx| {
                                    this.edit_llm_profile(&pid_edit);
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            ghost_button(
                                ("settings-llm-delete", idx),
                                "Delete",
                                tokens.status_err,
                                tokens,
                            )
                            .on_click(cx.listener(
                                move |this, _ev, _window, cx| {
                                    this.delete_llm_profile(&pid_delete);
                                    cx.notify();
                                },
                            )),
                        ),
                ),
        );
    }

    card.child(list).into_any_element()
}
