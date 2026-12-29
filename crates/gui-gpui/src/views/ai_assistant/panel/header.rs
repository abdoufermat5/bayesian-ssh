//! Agent panel header with provider/model switcher badge, session target, and verbosity toggles.

use bssh_gui_core::ai_control::{AgentTarget, ResponseVerbosity, SessionAgentState};
use gpui::{AnyElement, Context, FontWeight, Rgba, div, prelude::*, px};
use uuid::Uuid;

use crate::app::BsshWorkspace;
use crate::components::badges::{icon_button, status_dot};
use crate::theme_bridge::{PaletteTokens, icon};

pub(super) fn render_panel_header(
    ws: &BsshWorkspace,
    active_sid: Option<Uuid>,
    state: Option<&SessionAgentState>,
    has_profiles: bool,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let provider_label = active_sid
        .map(|sid| ws.core.ai_control.effective_label_for_session(sid))
        .unwrap_or_else(|| ws.core.ai_control.llm_backend_label());
    let is_offline = if let Some(s) = state {
        match s.profile_override_id.as_deref() {
            Some("offline") => true,
            Some(_) => false,
            None => ws.core.ai_control.llm_backend.is_none(),
        }
    } else {
        ws.core.ai_control.llm_backend.is_none()
    } || provider_label.to_ascii_lowercase().starts_with("offline");
    let picker_open = ws.ai_assistant.model_picker_open && has_profiles;
    let target = state
        .map(|s| s.target)
        .unwrap_or(AgentTarget::CurrentSession);
    let verbosity = state
        .map(|s| s.verbosity)
        .unwrap_or(ResponseVerbosity::Concise);
    let is_dedicated = matches!(target, AgentTarget::DedicatedAgentSession(_));
    let is_detailed = verbosity == ResponseVerbosity::Detailed;
    let hover_wash = tokens.hover_wash();

    let mut header = div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .gap(px(7.0))
        .px(px(12.0))
        .py(px(10.0))
        .border_b_1()
        .border_color(tokens.border_subtle)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .w_full()
                .min_w_0()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .min_w_0()
                        .flex_1()
                        .overflow_hidden()
                        .child(status_dot(
                            if is_offline {
                                tokens.text_muted
                            } else {
                                tokens.ai_amber
                            },
                            6.0,
                        ))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_primary)
                                .whitespace_nowrap()
                                .flex_shrink_0()
                                .child("Assistant IA"),
                        )
                        .child(
                            div()
                                .id("ai-panel-provider-badge")
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(4.0))
                                .h(px(20.0))
                                .px(px(6.5))
                                .min_w_0()
                                .max_w(px(180.0))
                                .rounded(px(5.0))
                                .bg(tokens.tint(
                                    if is_offline {
                                        tokens.text_muted
                                    } else {
                                        tokens.ai_amber
                                    },
                                    if picker_open { 0.22 } else { 0.12 },
                                ))
                                .border_1()
                                .border_color(tokens.tint(
                                    if is_offline {
                                        tokens.text_muted
                                    } else {
                                        tokens.ai_amber
                                    },
                                    if picker_open { 0.55 } else { 0.30 },
                                ))
                                .text_size(px(9.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if is_offline {
                                    tokens.text_muted
                                } else {
                                    tokens.ai_amber
                                })
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_wash))
                                .on_click(cx.listener(|this, _ev, _window, cx| {
                                    if this.core.ai_control.llm_profiles().is_empty() {
                                        this.ai_onboarding_forced = !this.ai_onboarding_forced;
                                        this.ai_assistant.model_picker_open = false;
                                        this.sync_llm_form_from_core();
                                    } else {
                                        this.ai_assistant.model_picker_open =
                                            !this.ai_assistant.model_picker_open;
                                    }
                                    cx.notify();
                                }))
                                .child(div().min_w_0().truncate().child(if is_offline {
                                    "Offline".to_string()
                                } else {
                                    provider_label
                                }))
                                .when(has_profiles, |el| {
                                    el.child(div().flex_shrink_0().child(icon(
                                        "chevron-down",
                                        10.0,
                                        if is_offline {
                                            tokens.text_muted
                                        } else {
                                            tokens.ai_amber
                                        },
                                    )))
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(2.0))
                        .flex_shrink_0()
                        .child(
                            icon_button("ai-panel-clear", "trash", tokens.text_muted, tokens)
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
                                    if let Some(sid) = active_sid {
                                        this.core.ai_control.clear_agent_session(sid);
                                        this.ai_assistant.expanded_reasoning.clear();
                                        this.ai_assistant.expanded_steps.clear();
                                        this.ai_assistant.approval_edit_open = false;
                                        this.ai_assistant.approval_reframe_open = false;
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            icon_button("ai-panel-export", "download", tokens.text_muted, tokens)
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
                                    if let Some(sid) = active_sid {
                                        this.export_ai_thread_markdown(sid, cx);
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            icon_button("ai-panel-close", "x", tokens.text_secondary, tokens)
                                .on_click(cx.listener(|this, _ev, window, cx| {
                                    this.ai_panel_open = false;
                                    this.ai_onboarding_forced = false;
                                    this.ai_assistant.model_picker_open = false;
                                    this.ai_assistant.composer_focused = false;
                                    this.ai_assistant.approval_edit_focused = false;
                                    this.ai_assistant.approval_reframe_focused = false;
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                })),
                        ),
                ),
        );

    // Target toggle + Verbosity toggle row
    header = header.child(
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(3.0))
                    .child(
                        toggle_chip(
                            "ai-target-current",
                            "Session courante",
                            !is_dedicated,
                            tokens.accent_sage,
                            tokens,
                        )
                        .on_click(cx.listener(
                            move |this, _ev, _window, cx| {
                                if let Some(sid) = active_sid {
                                    this.core
                                        .ai_control
                                        .set_agent_target(sid, AgentTarget::CurrentSession);
                                }
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        toggle_chip(
                            "ai-target-agent",
                            "Session agent",
                            is_dedicated,
                            tokens.ai_amber,
                            tokens,
                        )
                        .on_click(cx.listener(
                            move |this, _ev, _window, cx| {
                                if let Some(sid) = active_sid {
                                    this.open_or_create_dedicated_agent_session(sid);
                                }
                                cx.notify();
                            },
                        )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(3.0))
                    .child(
                        toggle_chip(
                            "ai-verb-concise",
                            "Concis",
                            !is_detailed,
                            tokens.accent_steel,
                            tokens,
                        )
                        .on_click(cx.listener(
                            move |this, _ev, _window, cx| {
                                if let Some(sid) = active_sid {
                                    this.core
                                        .ai_control
                                        .set_agent_verbosity(sid, ResponseVerbosity::Concise);
                                }
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        toggle_chip(
                            "ai-verb-detailed",
                            "Détaillé",
                            is_detailed,
                            tokens.accent_steel,
                            tokens,
                        )
                        .on_click(cx.listener(
                            move |this, _ev, _window, cx| {
                                if let Some(sid) = active_sid {
                                    this.core
                                        .ai_control
                                        .set_agent_verbosity(sid, ResponseVerbosity::Detailed);
                                }
                                cx.notify();
                            },
                        )),
                    ),
            ),
    );

    header.into_any_element()
}

fn toggle_chip(
    id: &'static str,
    label: &'static str,
    active: bool,
    accent: Rgba,
    tokens: &PaletteTokens,
) -> gpui::Stateful<gpui::Div> {
    let hover_wash = tokens.hover_wash();
    div()
        .id(id)
        .flex()
        .items_center()
        .h(px(21.0))
        .px(px(6.5))
        .rounded(px(5.0))
        .bg(if active {
            tokens.tint(accent, 0.14)
        } else {
            tokens.tint(tokens.bg_base, 0.45)
        })
        .border_1()
        .border_color(if active {
            tokens.tint(accent, 0.36)
        } else {
            tokens.border_subtle
        })
        .text_size(px(9.5))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(if active { accent } else { tokens.text_muted })
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |s| if active { s } else { s.bg(hover_wash) })
        .child(label)
}
