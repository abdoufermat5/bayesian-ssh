//! Per-session LLM provider and model picker popover rendered inside the Agent Panel.

use bayesian_ssh::services::ai::synthesis::{LlmBackend, LlmProfile, LlmProviderPreset};
use bssh_gui_core::ai_control::SessionAgentState;
use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};
use uuid::Uuid;

use crate::app::BsshWorkspace;
use crate::components::badges::status_dot;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, shadow_island};

fn backend_provider_and_model(backend: &LlmBackend) -> (&'static str, String) {
    match backend {
        LlmBackend::Ollama { model, .. } => ("Ollama", model.clone()),
        LlmBackend::Anthropic { model, .. } => ("Anthropic", model.clone()),
        LlmBackend::OpenAiCompatible {
            endpoint, model, ..
        } => (
            LlmProviderPreset::infer_from_endpoint(endpoint, false).label(),
            model.clone(),
        ),
        LlmBackend::LocalMcp { .. } => ("Local MCP", String::new()),
    }
}

pub(super) fn render_model_picker_popover(
    ws: &BsshWorkspace,
    active_sid: Option<Uuid>,
    state: Option<&SessionAgentState>,
    profiles: &[LlmProfile],
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let hover_wash = tokens.hover_wash();
    let active_global_id = ws.core.ai_control.active_llm_profile_id();
    let override_profile_id = state.and_then(|s| s.profile_override_id.as_deref());
    let override_model = state.and_then(|s| s.model_override.as_deref());
    let is_offline_selected = match override_profile_id {
        Some("offline") => true,
        Some(_) => false,
        None => ws.core.ai_control.llm_backend.is_none(),
    };
    let effective_profile_id = override_profile_id.or(active_global_id.as_deref());

    let mut list = div()
        .id("ai-model-picker-scroll")
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .max_h(px(280.0))
        .overflow_y_scroll()
        .p(px(6.0))
        .gap(px(4.0));

    for (p_idx, profile) in profiles.iter().enumerate() {
        let is_active_profile =
            !is_offline_selected && effective_profile_id == Some(profile.id.as_str());
        let (provider_tag, default_model) = backend_provider_and_model(&profile.backend);
        let mut models: Vec<String> = Vec::new();
        if !default_model.trim().is_empty() {
            models.push(default_model.clone());
        }
        for m in &profile.models {
            if !m.trim().is_empty() && !models.iter().any(|existing| existing == m) {
                models.push(m.clone());
            }
        }
        let pid_header = profile.id.clone();
        let default_model_header = default_model.clone();

        let mut section = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .p(px(6.0))
            .gap(px(5.0))
            .rounded(px(7.0))
            .bg(if is_active_profile {
                tokens.tint(tokens.ai_amber, 0.08)
            } else {
                tokens.tint(tokens.bg_base, 0.35)
            })
            .border_1()
            .border_color(if is_active_profile {
                tokens.tint(tokens.ai_amber, 0.28)
            } else {
                tokens.border_subtle
            })
            .child(
                div()
                    .id(("ai-picker-profile", p_idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .w_full()
                    .min_w_0()
                    .gap(px(6.0))
                    .px(px(3.0))
                    .py(px(1.5))
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_wash))
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        if let Some(sid) = active_sid {
                            let model_opt = (!default_model_header.trim().is_empty())
                                .then(|| default_model_header.clone());
                            this.core.ai_control.set_session_model_override(
                                sid,
                                Some(pid_header.clone()),
                                model_opt,
                            );
                        }
                        this.ai_assistant.model_picker_open = false;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .min_w_0()
                            .flex_1()
                            .child(status_dot(
                                if is_active_profile {
                                    tokens.ai_amber
                                } else {
                                    tokens.text_muted
                                },
                                5.5,
                            ))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(11.0))
                                    .font_weight(if is_active_profile {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if is_active_profile {
                                        tokens.text_primary
                                    } else {
                                        tokens.text_secondary
                                    })
                                    .child(profile.label.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(5.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(tokens.tint(tokens.text_primary, 0.06))
                                    .font_family(FONT_MONO)
                                    .text_size(px(9.0))
                                    .text_color(tokens.text_muted)
                                    .child(provider_tag),
                            ),
                    )
                    .when(is_active_profile, |el| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .child(icon("check", 11.5, tokens.ai_amber)),
                        )
                    }),
            );

        if !models.is_empty() {
            let mut chips = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .w_full()
                .min_w_0()
                .gap(px(4.0))
                .pl(px(10.0));
            for (m_idx, model_name) in models.into_iter().enumerate() {
                let is_active_model = is_active_profile
                    && match override_model {
                        Some(ov) => ov == model_name,
                        None => model_name == default_model,
                    };
                let pid = profile.id.clone();
                let chosen = model_name.clone();
                chips = chips.child(
                    div()
                        .id((
                            "ai-picker-model",
                            p_idx.saturating_mul(1000).saturating_add(m_idx),
                        ))
                        .px(px(6.5))
                        .py(px(2.5))
                        .rounded(px(5.0))
                        .bg(if is_active_model {
                            tokens.tint(tokens.ai_amber, 0.20)
                        } else {
                            tokens.tint(tokens.bg_elevated, 0.75)
                        })
                        .border_1()
                        .border_color(if is_active_model {
                            tokens.tint(tokens.ai_amber, 0.48)
                        } else {
                            tokens.border_subtle
                        })
                        .font_family(FONT_MONO)
                        .text_size(px(9.5))
                        .font_weight(if is_active_model {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if is_active_model {
                            tokens.ai_amber
                        } else {
                            tokens.text_secondary
                        })
                        .cursor_pointer()
                        .hover(move |s| if is_active_model { s } else { s.bg(hover_wash) })
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            if let Some(sid) = active_sid {
                                this.core.ai_control.set_session_model_override(
                                    sid,
                                    Some(pid.clone()),
                                    Some(chosen.clone()),
                                );
                            }
                            this.ai_assistant.model_picker_open = false;
                            cx.notify();
                        }))
                        .child(model_name),
                );
            }
            section = section.child(chips);
        }

        list = list.child(section);
    }

    div()
        .id("ai-model-picker-popover")
        .occlude()
        .absolute()
        .top(px(40.0))
        .left(px(10.0))
        .right(px(10.0))
        .flex()
        .flex_col()
        .rounded(px(10.0))
        .bg(tokens.bg_elevated)
        .border_1()
        .border_color(tokens.border_strong)
        .shadow(shadow_island())
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(10.0))
                .py(px(6.0))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .text_size(px(9.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_muted)
                        .child("MODEL FOR THIS SESSION"),
                )
                .child(
                    div()
                        .id("ai-model-picker-close")
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.ai_assistant.model_picker_open = false;
                            cx.notify();
                        }))
                        .child(icon("x", 11.0, tokens.text_muted)),
                ),
        )
        .child(list)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .px(px(8.0))
                .py(px(6.0))
                .border_t_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .id("ai-picker-offline")
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .h(px(24.0))
                        .px(px(8.0))
                        .rounded(px(6.0))
                        .bg(if is_offline_selected {
                            tokens.tint(tokens.text_muted, 0.16)
                        } else {
                            tokens.tint(tokens.bg_base, 0.45)
                        })
                        .border_1()
                        .border_color(if is_offline_selected {
                            tokens.tint(tokens.text_muted, 0.40)
                        } else {
                            tokens.border_subtle
                        })
                        .text_size(px(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if is_offline_selected {
                            tokens.text_primary
                        } else {
                            tokens.text_secondary
                        })
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_wash))
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            if let Some(sid) = active_sid {
                                this.core.ai_control.set_session_model_override(
                                    sid,
                                    Some("offline".to_string()),
                                    None,
                                );
                            }
                            this.ai_assistant.model_picker_open = false;
                            cx.notify();
                        }))
                        .child(status_dot(tokens.text_muted, 5.0))
                        .child("Offline (Heuristics)"),
                )
                .child(
                    div()
                        .id("ai-picker-manage-providers")
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .h(px(24.0))
                        .px(px(8.0))
                        .rounded(px(6.0))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.ai_amber)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_wash))
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.core.set_overlay(OverlayKind::None);
                            this.clear_all_field_focus();
                            this.core.set_mode(WorkspaceMode::Settings);
                            this.settings_tab = 5;
                            this.ai_assistant.model_picker_open = false;
                            this.sync_llm_form_from_core();
                            cx.notify();
                        }))
                        .child("Manage Providers…"),
                ),
        )
        .into_any_element()
}
