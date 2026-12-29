//! AI Synthesis LLM Provider configuration section (Ollama + real BYOK keyring/vault + env var).

use bayesian_ssh::services::ai::synthesis::{
    ApiKeyStatus, LlmBackend, LlmProfile, LlmProviderPreset, LlmSecretStore, inspect_api_key_spec,
    strip_secret_ref,
};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, primary_cta_button, sculpted_card, section_eyebrow, status_dot,
};
use crate::components::text_input::{render_secret_field, render_text_field};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

fn llm_backend_preset_endpoint_model(
    backend: &LlmBackend,
) -> (LlmProviderPreset, String, String) {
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

fn render_saved_providers_card(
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
                            .on_click(cx.listener(move |this, _ev, _window, cx| {
                                this.edit_llm_profile(&pid_edit);
                                cx.notify();
                            })),
                        )
                        .child(
                            ghost_button(
                                ("settings-llm-delete", idx),
                                "Delete",
                                tokens.status_err,
                                tokens,
                            )
                            .on_click(cx.listener(move |this, _ev, _window, cx| {
                                this.delete_llm_profile(&pid_delete);
                                cx.notify();
                            })),
                        ),
                ),
        );
    }

    card.child(list).into_any_element()
}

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
    let key_backend = edited_profile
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
            card = card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(7.0))
                    .bg(tokens.tint(tokens.status_err, 0.10))
                    .border_1()
                    .border_color(tokens.tint(tokens.status_err, 0.28))
                    .text_size(px(11.0))
                    .text_color(tokens.status_err)
                    .child(icon("alert", 13.0, tokens.status_err))
                    .child(format!("Model discovery failed: {models_err}")),
            );
        }

        if !synth_state.available_models.is_empty() {
            let total_models = synth_state.available_models.len();
            let filter_lower = ws.llm_model_filter_field.value.trim().to_ascii_lowercase();
            let filtered_models: Vec<&String> = synth_state
                .available_models
                .iter()
                .filter(|m| filter_lower.is_empty() || m.to_ascii_lowercase().contains(&filter_lower))
                .collect();
            let shown_count = filtered_models.len();
            let active_model = ws.llm_fields[1].value.trim().to_string();

            let mut model_chips = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(6.0))
                .w_full();
            for (idx, model_id) in filtered_models.into_iter().enumerate() {
                let is_sel = model_id == &active_model;
                let chosen = model_id.clone();
                model_chips = model_chips.child(
                    div()
                        .id(("settings-llm-model-chip", idx))
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .bg(if is_sel {
                            tokens.tint(tokens.ai_amber, 0.18)
                        } else {
                            tokens.tint(tokens.bg_base, 0.5)
                        })
                        .border_1()
                        .border_color(if is_sel {
                            tokens.tint(tokens.ai_amber, 0.45)
                        } else {
                            tokens.border_subtle
                        })
                        .text_size(px(10.5))
                        .text_color(if is_sel {
                            tokens.ai_amber
                        } else {
                            tokens.text_secondary
                        })
                        .cursor_pointer()
                        .hover(move |s| if is_sel { s } else { s.bg(hover_wash) })
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            this.llm_fields[1].set_value(chosen.clone());
                            this.save_discovered_models_to_profile(false);
                            cx.notify();
                        }))
                        .child(model_id.clone()),
                );
            }

            let count_label = if filter_lower.is_empty() {
                format!("{total_models} models")
            } else {
                format!("{shown_count} / {total_models} models")
            };

            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .pt(px(2.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div().w(px(240.0)).child(
                                    render_text_field(
                                        "settings-llm-model-filter",
                                        &ws.llm_model_filter_field,
                                        ws.llm_model_filter_focused,
                                        Some("search"),
                                        tokens,
                                    )
                                    .on_click(cx.listener(|this, _ev, window, cx| {
                                        this.llm_model_filter_focused = true;
                                        this.llm_active_field = None;
                                        this.timezone_custom_focused = false;
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    })),
                                ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(pill_chip(count_label, tokens.text_muted, tokens))
                                    .child(
                                        ghost_button(
                                            "settings-llm-save-models",
                                            "Save to profile",
                                            tokens.ai_amber,
                                            tokens,
                                        )
                                        .on_click(cx.listener(|this, _ev, _window, cx| {
                                            this.save_discovered_models_to_profile(true);
                                            cx.notify();
                                        })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("settings-llm-models-scroll")
                            .max_h(px(148.0))
                            .overflow_y_scroll()
                            .pr(px(4.0))
                            .child(if shown_count == 0 {
                                div()
                                    .py(px(6.0))
                                    .text_size(px(11.0))
                                    .text_color(tokens.text_muted)
                                    .child("No models match filter")
                                    .into_any_element()
                            } else {
                                model_chips.into_any_element()
                            }),
                    ),
            );
        }

        if preset.needs_api_key_field() {
            let key_row = div()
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
                        .min_w(px(260.0))
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(tokens.text_muted)
                                .child("API Key (stored encrypted in OS keyring / vault)"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div().flex_1().min_w_0().child(
                                        render_secret_field(
                                            "settings-llm-api-key",
                                            &ws.llm_fields[2],
                                            ws.llm_active_field == Some(2),
                                            Some("key"),
                                            tokens,
                                        )
                                        .on_click(
                                            cx.listener(|this, _ev, window, cx| {
                                                this.llm_active_field = Some(2);
                                                this.llm_model_filter_focused = false;
                                                this.timezone_custom_focused = false;
                                                this.terminal_font_focused = false;
                                                this.vault_passphrase_focused = false;
                                                this.vault_secret_focused = false;
                                                window.focus(&this.focus_handle, cx);
                                                cx.notify();
                                            }),
                                        ),
                                    ),
                                )
                                .when(has_stored_key, |el| {
                                    el.child(
                                        ghost_button(
                                            "settings-llm-clear-key",
                                            "Clear Key",
                                            tokens.status_err,
                                            tokens,
                                        )
                                        .on_click(
                                            cx.listener(|this, _ev, _window, cx| {
                                                this.clear_llm_stored_key();
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .w(px(230.0))
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(tokens.text_muted)
                                .child("Or Env Var Name (optional)"),
                        )
                        .child(
                            render_text_field(
                                "settings-llm-env",
                                &ws.llm_fields[3],
                                ws.llm_active_field == Some(3),
                                Some("terminal"),
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, window, cx| {
                                    this.llm_active_field = Some(3);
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
                );

            card = card.child(key_row);
        }
    }

    let mut footer_left = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.0));
    if let Some(status) = live_key_status {
        let ready = status.is_ready();
        footer_left = footer_left.child(pill_chip(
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

    let test_btn = if synth_state.test_busy {
        ghost_button(
            "settings-llm-test-btn",
            "Testing…",
            tokens.text_muted,
            tokens,
        )
        .cursor_default()
        .into_any_element()
    } else {
        ghost_button(
            "settings-llm-test-btn",
            "Test Connection",
            tokens.text_primary,
            tokens,
        )
        .on_click(cx.listener(|this, _ev, _window, cx| {
            if this.save_llm_provider_settings() {
                this.core.ai_control.test_llm_connection_async();
            }
            cx.notify();
        }))
        .into_any_element()
    };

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
                    .child(test_btn)
                    .child(
                        primary_cta_button("settings-llm-save-btn", "Save Provider", tokens)
                            .on_click(cx.listener(|this, _ev, _window, cx| {
                                if this.save_llm_provider_settings() {
                                    this.llm_active_field = None;
                                }
                                cx.notify();
                            })),
                    ),
            ),
    );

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
