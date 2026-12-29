//! Zed `agent_ui`-style collapsible right-side AI Assistant panel with Warp-style approval cards.

use bayesian_ssh::services::ai::synthesis::{LlmBackend, LlmProfile, LlmProviderPreset};
use bssh_gui_core::ai_control::{
    AgentEntryKind, AgentTarget, CommandStepStatus, PendingCommandApproval, QuickAiAction,
    ResponseVerbosity, SessionAgentState,
};
use bssh_gui_core::events::{OverlayKind, ToastLevel, WorkspaceMode};
use gpui::{AnyElement, ClipboardItem, Context, FontWeight, Rgba, div, prelude::*, px};
use uuid::Uuid;

use super::format_context_chip;
use super::onboarding::render_onboarding_card;
use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, icon_button, pill_chip, risk_badge, status_dot, tinted_button,
};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, shadow_island};

/// Renders the collapsible right-side Agent Panel docked beside the terminal in Focus/Canvas mode.
pub fn render_agent_panel(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> Option<AnyElement> {
    if !ws.ai_panel_open {
        return None;
    }

    let vw = ws.last_viewport_width.max(960.0);
    let max_w = (vw - 340.0).clamp(380.0, 860.0);
    let panel_w = ws.splits.ai_panel_width.clamp(290.0, max_w);
    let active_sid = ws.core.active_session_id();
    let agent_state = active_sid.map(|sid| ws.core.ai_control.agent_session_state(sid));
    let profiles = ws.core.ai_control.llm_profiles();
    let show_onboarding = ws.ai_onboarding_forced
        || (ws.core.ai_control.llm_backend.is_none() && !ws.ai_onboarding_dismissed);
    let popover = (ws.ai_assistant.model_picker_open && !profiles.is_empty()).then(|| {
        render_model_picker_popover(ws, active_sid, agent_state.as_ref(), &profiles, tokens, cx)
    });

    let panel = div()
        .id("ai-agent-panel")
        .relative()
        .flex()
        .flex_col()
        .w(px(panel_w))
        .flex_shrink_0()
        .h_full()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        .bg(tokens.bg_surface)
        .border_l_1()
        .border_color(tokens.border_subtle)
        .child(render_panel_header(
            ws,
            active_sid,
            agent_state.as_ref(),
            !profiles.is_empty(),
            tokens,
            cx,
        ));

    if show_onboarding {
        return Some(
            panel
                .child(render_onboarding_card(ws, tokens, cx))
                .when_some(popover, |el, pop| el.child(pop))
                .into_any_element(),
        );
    }

    let approval_card = active_sid.and_then(|sid| {
        agent_state
            .as_ref()
            .and_then(|s| s.pending_approval.as_ref())
            .map(|pending| render_approval_card(ws, sid, pending, tokens, cx))
    });

    // Check if the user manually scrolled up away from the bottom.
    let max_scroll_y = ws.ai_assistant.thread_scroll.max_offset().y.as_f32();
    let cur_scroll_y = (-ws.ai_assistant.thread_scroll.offset().y.as_f32()).max(0.0);
    let show_jump_bottom = max_scroll_y > 40.0 && (max_scroll_y - cur_scroll_y) > 90.0;
    let is_streaming_or_busy = agent_state.as_ref().is_some_and(|s| s.busy);
    if is_streaming_or_busy && !show_jump_bottom {
        ws.ai_assistant.thread_scroll.scroll_to_bottom();
    }

    // Wrap all items inside a `flex_shrink_0` inner column so GPUI/Taffy NEVER squishes
    // messages vertically — every bubble, step, and approval card keeps natural height
    // and scrolls smoothly inside `#ai-assistant-thread-scroll`.
    let mut thread_content = div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .px(px(12.0))
        .pt(px(10.0))
        .pb(px(18.0))
        .gap(px(9.0));

    match agent_state.as_ref() {
        Some(state) if !state.entries.is_empty() => {
            let last_err_ref = state.last_error.as_deref();
            for (idx, entry) in state.entries.iter().enumerate() {
                // Skip empty placeholder assistant bubbles left when a request failed before output.
                if let AgentEntryKind::AssistantText {
                    text,
                    reasoning,
                    streaming,
                    offline,
                } = &entry.kind
                    && !*streaming
                    && !*offline
                    && text.trim().is_empty()
                    && reasoning.trim().is_empty()
                {
                    continue;
                }
                // Avoid rendering the exact same LLM error twice (Notice + last_error banner).
                if let (AgentEntryKind::Notice { text, is_warning: true }, Some(err)) =
                    (&entry.kind, last_err_ref)
                    && (text == err || text.strip_prefix("LLM error: ") == Some(err))
                {
                    continue;
                }
                thread_content =
                    thread_content.child(render_entry(ws, idx, entry.id, &entry.kind, tokens, cx));
            }
            if let Some(ref err) = state.last_error {
                let err_has_profiles = !profiles.is_empty();
                thread_content = thread_content.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_shrink_0()
                        .w_full()
                        .min_w_0()
                        .gap(px(6.0))
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .bg(tokens.tint(tokens.status_err, 0.10))
                        .border_1()
                        .border_color(tokens.tint(tokens.status_err, 0.30))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(px(11.0))
                                .line_height(px(15.5))
                                .text_color(tokens.status_err)
                                .child(err.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    ghost_button(
                                        "ai-err-switch-model",
                                        if err_has_profiles {
                                            "Switch model"
                                        } else {
                                            "Configure provider"
                                        },
                                        tokens.ai_amber,
                                        tokens,
                                    )
                                    .on_click(cx.listener(
                                        |this, _ev, _window, cx| {
                                            if this.core.ai_control.llm_profiles().is_empty() {
                                                this.ai_onboarding_forced = true;
                                                this.sync_llm_form_from_core();
                                            } else {
                                                this.ai_assistant.model_picker_open = true;
                                            }
                                            cx.notify();
                                        },
                                    )),
                                ),
                        ),
                );
            }
        }
        _ => {
            thread_content = thread_content.child(render_empty_thread(tokens, cx));
        }
    }

    if let Some(card) = approval_card {
        thread_content = thread_content.child(card);
    }

    let thread = div()
        .id("ai-assistant-thread-scroll")
        .track_scroll(&ws.ai_assistant.thread_scroll)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .w_full()
        .overflow_y_scroll()
        .child(thread_content);

    let thread_area = div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .w_full()
        .overflow_hidden()
        .child(thread)
        .when(show_jump_bottom, |el| {
            let hover_wash = tokens.hover_wash();
            el.child(
                div()
                    .id("ai-thread-jump-bottom")
                    .absolute()
                    .bottom(px(10.0))
                    .right(px(14.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .h(px(26.0))
                    .px(px(10.0))
                    .rounded_full()
                    .bg(tokens.bg_elevated)
                    .border_1()
                    .border_color(tokens.border_strong)
                    .shadow(shadow_island())
                    .text_size(px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens.ai_amber)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_wash))
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.ai_assistant.thread_scroll.scroll_to_bottom();
                        cx.notify();
                    }))
                    .child("↓ Latest"),
            )
        });

    let footer = render_panel_footer(ws, active_sid, agent_state.as_ref(), tokens, cx);

    Some(
        panel
            .child(thread_area)
            .child(footer)
            .when_some(popover, |el, pop| el.child(pop))
            .into_any_element(),
    )
}

fn render_panel_header(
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
    let target = state.map(|s| s.target).unwrap_or(AgentTarget::CurrentSession);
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
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .child(if is_offline {
                                            "Offline".to_string()
                                        } else {
                                            provider_label
                                        }),
                                )
                                .when(has_profiles, |el| {
                                    el.child(
                                        div().flex_shrink_0().child(icon(
                                            "chevron-down",
                                            10.0,
                                            if is_offline {
                                                tokens.text_muted
                                            } else {
                                                tokens.ai_amber
                                            },
                                        )),
                                    )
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
                    .child(toggle_chip(
                        "ai-target-current",
                        "Session courante",
                        !is_dedicated,
                        tokens.accent_sage,
                        tokens,
                    )
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        if let Some(sid) = active_sid {
                            this.core
                                .ai_control
                                .set_agent_target(sid, AgentTarget::CurrentSession);
                        }
                        cx.notify();
                    })))
                    .child(toggle_chip(
                        "ai-target-agent",
                        "Session agent",
                        is_dedicated,
                        tokens.ai_amber,
                        tokens,
                    )
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        if let Some(sid) = active_sid {
                            this.open_or_create_dedicated_agent_session(sid);
                        }
                        cx.notify();
                    }))),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(3.0))
                    .child(toggle_chip(
                        "ai-verb-concise",
                        "Concis",
                        !is_detailed,
                        tokens.accent_steel,
                        tokens,
                    )
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        if let Some(sid) = active_sid {
                            this.core
                                .ai_control
                                .set_agent_verbosity(sid, ResponseVerbosity::Concise);
                        }
                        cx.notify();
                    })))
                    .child(toggle_chip(
                        "ai-verb-detailed",
                        "Détaillé",
                        is_detailed,
                        tokens.accent_steel,
                        tokens,
                    )
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        if let Some(sid) = active_sid {
                            this.core
                                .ai_control
                                .set_agent_verbosity(sid, ResponseVerbosity::Detailed);
                        }
                        cx.notify();
                    }))),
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

fn render_empty_thread(
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .items_start()
        .gap(px(9.0))
        .py(px(14.0))
        .px(px(4.0))
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tokens.text_secondary)
                .child("Ask anything about the active terminal session."),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(6.0))
                .children(
                    super::QUICK_ACTIONS
                        .into_iter()
                        .enumerate()
                        .map(|(idx, (action, label, _))| {
                            ghost_button(
                                ("ai-empty-quick", idx),
                                label,
                                tokens.text_secondary,
                                tokens,
                            )
                            .on_click(cx.listener(move |this, _ev, window, cx| {
                                this.submit_ai_turn(String::new(), action, window, cx);
                                cx.notify();
                            }))
                        }),
                ),
        )
        .into_any_element()
}

fn render_entry(
    ws: &BsshWorkspace,
    idx: usize,
    entry_id: Uuid,
    entry: &AgentEntryKind,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    match entry {
        AgentEntryKind::UserPrompt { text, .. } => div()
            .flex()
            .justify_end()
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .child(
                div()
                    .max_w(px((ws.splits.ai_panel_width * 0.86).clamp(220.0, 680.0)))
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(9.0))
                    .bg(tokens.bg_elevated)
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .text_size(px(11.5))
                    .line_height(px(16.5))
                    .text_color(tokens.text_primary)
                    .child(text.clone()),
            )
            .into_any_element(),
        AgentEntryKind::AssistantText {
            text,
            reasoning,
            streaming,
            offline,
        } => {
            let expanded = ws.ai_assistant.expanded_reasoning.contains(&entry_id);
            let copy_all = text.clone();
            let hover_wash = tokens.hover_wash();
            let mut card = div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .gap(px(6.0))
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(9.0))
                .bg(tokens.tint(tokens.bg_base, 0.55))
                .border_1()
                .border_color(tokens.border_subtle);

            if *offline || *streaming || !text.trim().is_empty() {
                card = card.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .w_full()
                        .min_w_0()
                        .gap(px(5.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .when(*offline, |el| {
                                    el.child(pill_chip(
                                        "Mode hors-ligne",
                                        tokens.text_muted,
                                        tokens,
                                    ))
                                })
                                .when(*streaming, |el| {
                                    el.child(pill_chip("Streaming…", tokens.ai_amber, tokens))
                                }),
                        )
                        .when(!*streaming && !text.trim().is_empty(), |el| {
                            el.child(
                                div()
                                    .id(("ai-msg-copy", idx))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(3.0))
                                    .px(px(5.5))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .text_size(px(9.5))
                                    .text_color(tokens.text_muted)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(hover_wash))
                                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_all.clone(),
                                        ));
                                        this.push_toast("Copied assistant reply");
                                        cx.notify();
                                    }))
                                    .child(icon("copy", 10.0, tokens.text_muted))
                                    .child("Copy"),
                            )
                        }),
                );
            }

            if !reasoning.trim().is_empty() {
                let reason_text = reasoning;
                let hover_wash = tokens.hover_wash();
                card = card.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_shrink_0()
                        .w_full()
                        .min_w_0()
                        .gap(px(4.0))
                        .rounded(px(6.0))
                        .bg(tokens.tint(tokens.text_primary, 0.03))
                        .border_1()
                        .border_color(tokens.border_subtle)
                        .child(
                            div()
                                .id(("ai-reasoning-toggle", idx))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .px(px(7.0))
                                .py(px(4.0))
                                .text_size(px(10.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tokens.text_muted)
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_wash))
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
                                    if !this.ai_assistant.expanded_reasoning.remove(&entry_id) {
                                        this.ai_assistant.expanded_reasoning.insert(entry_id);
                                    }
                                    cx.notify();
                                }))
                                .child(icon("chevron-right", 10.5, tokens.text_muted))
                                .child(if expanded {
                                    "Hide reasoning"
                                } else {
                                    "Show reasoning"
                                }),
                        )
                        .when(expanded, |el| {
                            el.child(
                                div()
                                    .px(px(8.0))
                                    .pb(px(6.0))
                                    .child(super::markdown::render_markdown(
                                        reason_text,
                                        idx.saturating_add(500_000),
                                        10.5,
                                        true,
                                        tokens,
                                        cx,
                                    )),
                            )
                        }),
                );
            }

            card.child(super::markdown::render_markdown(
                text, idx, 11.5, false, tokens, cx,
            ))
            .into_any_element()
        }
        AgentEntryKind::CommandStep {
            command,
            status,
            exit_code,
            output_tail,
            risk_tags,
            risk_level,
        } => {
            let expanded = ws.ai_assistant.expanded_steps.contains(&entry_id);
            let (dot_color, status_label) = match status {
                CommandStepStatus::Running => (tokens.ai_amber, "Running"),
                CommandStepStatus::Completed => (tokens.status_ok, "OK"),
                CommandStepStatus::Failed => (tokens.status_err, "Failed"),
                CommandStepStatus::WaitingApproval => (tokens.ai_amber, "Approval"),
                CommandStepStatus::Blocked => (tokens.status_err, "Blocked"),
                CommandStepStatus::Cancelled => (tokens.text_muted, "Cancelled"),
                CommandStepStatus::Paused => (tokens.ai_amber, "Paused"),
                CommandStepStatus::InteractiveWait => (tokens.accent_steel, "Input"),
            };
            let hover_wash = tokens.hover_wash();

            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .rounded(px(8.0))
                .bg(tokens.bg_base)
                .border_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .id(("ai-step-toggle", idx))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .gap(px(6.0))
                        .px(px(9.0))
                        .py(px(6.0))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_wash))
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            if !this.ai_assistant.expanded_steps.remove(&entry_id) {
                                this.ai_assistant.expanded_steps.insert(entry_id);
                            }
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
                                .overflow_hidden()
                                .child(status_dot(dot_color, 5.5))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .font_family(FONT_MONO)
                                        .text_size(px(10.5))
                                        .text_color(tokens.text_primary)
                                        .truncate()
                                        .child(command.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(4.0))
                                .flex_shrink_0()
                                .when_some(*exit_code, |el, code| {
                                    el.child(pill_chip(
                                        format!("exit {code}"),
                                        if code == 0 {
                                            tokens.status_ok
                                        } else {
                                            tokens.status_err
                                        },
                                        tokens,
                                    ))
                                })
                                .child(risk_badge(risk_level, tokens))
                                .child(pill_chip(status_label, dot_color, tokens)),
                        ),
                )
                .when(expanded, |el| {
                    let preview = truncate_tail(output_tail, 18);
                    let copy_out = bayesian_ssh::services::ai::synthesis::strip_ansi_escapes(
                        output_tail,
                    );
                    el.child(
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .min_w_0()
                            .gap(px(5.0))
                            .px(px(9.0))
                            .pb(px(8.0))
                            .border_t_1()
                            .border_color(tokens.border_subtle)
                            .pt(px(6.0))
                            .when(!risk_tags.is_empty(), |inner| {
                                inner.child(
                                    div().flex().flex_row().flex_wrap().gap(px(4.0)).children(
                                        risk_tags
                                            .iter()
                                            .map(|t| pill_chip(t.clone(), tokens.ai_amber, tokens)),
                                    ),
                                )
                            })
                            .when(!preview.is_empty(), |inner| {
                                let clean_preview =
                                    bayesian_ssh::services::ai::synthesis::strip_ansi_escapes(
                                        &preview,
                                    );
                                inner
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .justify_end()
                                            .w_full()
                                            .child(
                                                div()
                                                    .id(("ai-step-copy-out", idx))
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(3.0))
                                                    .px(px(5.5))
                                                    .py(px(1.5))
                                                    .rounded(px(4.0))
                                                    .text_size(px(9.0))
                                                    .text_color(tokens.text_muted)
                                                    .cursor_pointer()
                                                    .hover(move |s| s.bg(hover_wash))
                                                    .on_click(cx.listener(
                                                        move |this, _ev, _window, cx| {
                                                            cx.write_to_clipboard(
                                                                ClipboardItem::new_string(
                                                                    copy_out.clone(),
                                                                ),
                                                            );
                                                            this.push_toast(
                                                                "Copied step output",
                                                            );
                                                            cx.notify();
                                                        },
                                                    ))
                                                    .child(icon(
                                                        "copy",
                                                        9.5,
                                                        tokens.text_muted,
                                                    ))
                                                    .child("Copy output"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id(("ai-step-out", idx))
                                            .w_full()
                                            .min_w_0()
                                            .overflow_x_scroll()
                                            .px(px(8.0))
                                            .py(px(6.0))
                                            .rounded(px(6.0))
                                            .bg(tokens.bg_surface)
                                            .border_1()
                                            .border_color(tokens.border_subtle)
                                            .font_family(FONT_MONO)
                                            .text_size(px(10.0))
                                            .line_height(px(14.5))
                                            .text_color(tokens.text_secondary)
                                            .whitespace_nowrap()
                                            .child(clean_preview),
                                    )
                            }),
                    )
                })
                .into_any_element()
        }
        AgentEntryKind::Notice { text, is_warning } => {
            let fg = if *is_warning {
                tokens.ai_amber
            } else {
                tokens.text_muted
            };
            div()
                .flex()
                .flex_row()
                .flex_shrink_0()
                .items_center()
                .w_full()
                .min_w_0()
                .gap(px(6.0))
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .bg(tokens.tint(fg, 0.08))
                .border_1()
                .border_color(tokens.tint(fg, 0.22))
                .text_size(px(10.5))
                .text_color(fg)
                .child(
                    div().flex_shrink_0().child(icon(
                        if *is_warning { "alert" } else { "shield" },
                        11.5,
                        fg,
                    )),
                )
                .child(div().min_w_0().flex_1().child(text.clone()))
                .into_any_element()
        }
    }
}

fn render_approval_card(
    ws: &BsshWorkspace,
    sid: Uuid,
    pending: &PendingCommandApproval,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let destructive = pending.is_destructive_or_denied;
    let border_accent = if destructive {
        tokens.status_err
    } else {
        tokens.ai_amber
    };
    let display_cmd = if ws.ai_assistant.approval_edit_open
        && ws.ai_assistant.approval_edit_id == Some(pending.id)
    {
        ws.ai_assistant.approval_edit_field.value.clone()
    } else {
        pending.editable_command.clone()
    };
    let prefill_cmd = display_cmd.clone();
    let initial_edit_cmd = pending.editable_command.clone();
    let pending_id = pending.id;
    let edit_active = ws.ai_assistant.approval_edit_open
        && ws.ai_assistant.approval_edit_id == Some(pending.id);

    let mut card = div()
        .id("ai-approval-card")
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .gap(px(7.0))
        .p(px(11.0))
        .rounded(px(10.0))
        .bg(tokens.bg_elevated)
        .border_1()
        .border_color(tokens.tint(border_accent, 0.45))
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
                        .child(status_dot(border_accent, 6.0))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(border_accent)
                                .child(if destructive {
                                    "ACTION BLOQUÉE / DESTRUCTIVE"
                                } else {
                                    "APPROBATION REQUISE"
                                }),
                        ),
                )
                .child(div().flex_shrink_0().child(risk_badge(&pending.risk_level, tokens))),
        );

    if edit_active && !destructive {
        card = card.child(
            render_text_field(
                "ai-approval-edit-input",
                &ws.ai_assistant.approval_edit_field,
                ws.ai_assistant.approval_edit_focused,
                Some("terminal"),
                tokens,
            )
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.ai_assistant.approval_edit_focused = true;
                this.ai_assistant.approval_reframe_focused = false;
                this.ai_assistant.composer_focused = false;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        );
    } else {
        card = card.child(
            div()
                .id("ai-approval-cmd-scroll")
                .w_full()
                .min_w_0()
                .max_h(px(150.0))
                .overflow_y_scroll()
                .overflow_x_scroll()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(7.0))
                .bg(tokens.bg_base)
                .border_1()
                .border_color(tokens.border_subtle)
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .line_height(px(15.0))
                .text_color(tokens.text_primary)
                .child(pending.command.clone()),
        );
    }

    card = card
        .when(!pending.explanation.trim().is_empty(), |el| {
            el.child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(px(11.0))
                    .line_height(px(15.5))
                    .text_color(tokens.text_secondary)
                    .child(pending.explanation.clone()),
            )
        })
        .child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .gap(px(2.5))
                .text_size(px(10.5))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_color(tokens.text_secondary)
                        .child(format!("Impact: {}", pending.impact)),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_color(tokens.text_muted)
                        .child(format!("Rollback: {}", pending.rollback)),
                ),
        )
        .when(!pending.risk_tags.is_empty(), |el| {
            el.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .w_full()
                    .min_w_0()
                    .gap(px(4.0))
                    .children(
                        pending
                            .risk_tags
                            .iter()
                            .map(|tag| pill_chip(tag.clone(), border_accent, tokens)),
                    ),
            )
        })
        .when(!pending.reason.trim().is_empty(), |el| {
            el.child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(px(10.0))
                    .line_height(px(14.0))
                    .text_color(tokens.text_muted)
                    .child(pending.reason.clone()),
            )
        });

    if ws.ai_assistant.approval_reframe_open && !destructive {
        card = card.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    div().flex_1().min_w_0().child(
                        render_text_field(
                            "ai-approval-reframe-input",
                            &ws.ai_assistant.approval_reframe_field,
                            ws.ai_assistant.approval_reframe_focused,
                            Some("refresh"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.ai_assistant.approval_reframe_focused = true;
                            this.ai_assistant.approval_edit_focused = false;
                            this.ai_assistant.composer_focused = false;
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
                )
                .child(
                    ghost_button("ai-approval-reframe-send", "Envoyer", tokens.accent_sage, tokens)
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            let fb = this
                                .ai_assistant
                                .approval_reframe_field
                                .value
                                .trim()
                                .to_string();
                            if !fb.is_empty() {
                                this.core.ai_control.reframe_pending_command(sid, fb);
                                this.ai_assistant.approval_reframe_field.clear();
                                this.ai_assistant.approval_reframe_open = false;
                                this.ai_assistant.approval_reframe_focused = false;
                                this.wake_animations();
                            }
                            cx.notify();
                        })),
                ),
        );
    }

    // Action row:
    // SECURITY INVARIANT: destructive/denied commands MUST NOT expose an `Exécuter` button.
    let actions = if destructive {
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .child(
                tinted_button(
                    "ai-approval-insert-only",
                    "Insérer seulement",
                    tokens.ai_amber,
                    tokens,
                )
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    let safe = bssh_gui_core::app_core::AppCore::sanitize_shell_prefill(&prefill_cmd);
                    if !safe.is_empty() && this.core.prefill_command_to_session(sid, &safe) {
                        this.core.ai_control.reject_pending_command(sid);
                        this.push_toast("Inserted command into prompt (not executed)");
                        window.focus(&this.focus_handle, cx);
                    } else {
                        this.push_toast_with_level(
                            ToastLevel::Warning,
                            "Unable to pre-fill command into active session",
                        );
                    }
                    cx.notify();
                })),
            )
            .child(
                ghost_button("ai-approval-dismiss", "Ignorer", tokens.text_muted, tokens)
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.core.ai_control.reject_pending_command(sid);
                        cx.notify();
                    })),
            )
    } else {
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(5.0))
            .child(
                tinted_button("ai-approval-run", "Exécuter", tokens.status_ok, tokens)
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        let edited = if this.ai_assistant.approval_edit_open
                            && this.ai_assistant.approval_edit_id == Some(pending_id)
                        {
                            let val = this.ai_assistant.approval_edit_field.value.trim().to_string();
                            (!val.is_empty()).then_some(val)
                        } else {
                            None
                        };
                        if let Err(err) =
                            this.core
                                .ai_control
                                .approve_pending_command(sid, edited, true)
                        {
                            this.push_toast_with_level(
                                ToastLevel::Warning,
                                format!("Command blocked: {err}"),
                            );
                        }
                        this.ai_assistant.approval_edit_open = false;
                        this.ai_assistant.approval_edit_focused = false;
                        this.wake_animations();
                        cx.notify();
                    })),
            )
            .child(
                ghost_button("ai-approval-edit", "Éditer", tokens.text_secondary, tokens)
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        let opening = !(this.ai_assistant.approval_edit_open
                            && this.ai_assistant.approval_edit_id == Some(pending_id));
                        this.ai_assistant.approval_edit_open = opening;
                        this.ai_assistant.approval_edit_id = Some(pending_id);
                        if opening {
                            this.ai_assistant
                                .approval_edit_field
                                .set_value(initial_edit_cmd.clone());
                            this.ai_assistant.approval_edit_focused = true;
                            this.ai_assistant.approval_reframe_focused = false;
                            this.ai_assistant.composer_focused = false;
                        } else {
                            this.ai_assistant.approval_edit_focused = false;
                        }
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    })),
            )
            .child(
                ghost_button("ai-approval-insert", "Insérer", tokens.ai_amber, tokens)
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        let safe = bssh_gui_core::app_core::AppCore::sanitize_shell_prefill(&prefill_cmd);
                        if !safe.is_empty() && this.core.prefill_command_to_session(sid, &safe) {
                            this.core.ai_control.reject_pending_command(sid);
                            this.push_toast("Inserted command into prompt (not executed)");
                            window.focus(&this.focus_handle, cx);
                        }
                        cx.notify();
                    })),
            )
            .child(
                ghost_button(
                    "ai-approval-reframe",
                    "Recadrer",
                    tokens.accent_steel,
                    tokens,
                )
                .on_click(cx.listener(|this, _ev, window, cx| {
                    this.ai_assistant.approval_reframe_open =
                        !this.ai_assistant.approval_reframe_open;
                    this.ai_assistant.approval_reframe_focused =
                        this.ai_assistant.approval_reframe_open;
                    if this.ai_assistant.approval_reframe_focused {
                        this.ai_assistant.approval_edit_focused = false;
                        this.ai_assistant.composer_focused = false;
                    }
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                })),
            )
            .child(
                ghost_button("ai-approval-dismiss", "Ignorer", tokens.text_muted, tokens)
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.core.ai_control.reject_pending_command(sid);
                        this.ai_assistant.approval_edit_open = false;
                        this.ai_assistant.approval_reframe_open = false;
                        cx.notify();
                    })),
            )
    };

    div()
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .child(card.child(actions))
        .into_any_element()
}

fn backend_provider_and_model(backend: &LlmBackend) -> (&'static str, String) {
    match backend {
        LlmBackend::Ollama { model, .. } => ("Ollama", model.clone()),
        LlmBackend::Anthropic { model, .. } => ("Anthropic", model.clone()),
        LlmBackend::OpenAiCompatible { endpoint, model, .. } => (
            LlmProviderPreset::infer_from_endpoint(endpoint, false).label(),
            model.clone(),
        ),
        LlmBackend::LocalMcp { .. } => ("Local MCP", String::new()),
    }
}

fn render_model_picker_popover(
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
        let is_active_profile = !is_offline_selected && effective_profile_id == Some(profile.id.as_str());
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
                        .id(("ai-picker-model", p_idx.saturating_mul(1000).saturating_add(m_idx)))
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

fn render_panel_footer(
    ws: &BsshWorkspace,
    active_sid: Option<Uuid>,
    state: Option<&SessionAgentState>,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let busy = state.is_some_and(|s| s.busy);
    let paused = state.is_some_and(|s| s.paused_by_human);
    let ctx_chip = state
        .and_then(|s| s.context_summary.as_ref())
        .map(|c| format_context_chip(c, false))
        .unwrap_or_else(|| "aucune session".to_string());

    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .gap(px(7.0))
        .px(px(12.0))
        .py(px(10.0))
        .border_t_1()
        .border_color(tokens.border_subtle)
        .when(busy || paused, |el| {
            el.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(7.0))
                    .bg(tokens.tint(tokens.ai_amber, 0.10))
                    .border_1()
                    .border_color(tokens.tint(tokens.ai_amber, 0.28))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(status_dot(tokens.ai_amber, 5.5))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(tokens.ai_amber)
                                    .child(if paused {
                                        "En pause (saisie humaine détectée)"
                                    } else {
                                        "Agent en cours…"
                                    }),
                            ),
                    )
                    .child(if paused {
                        tinted_button("ai-panel-resume", "Reprendre", tokens.status_ok, tokens)
                            .on_click(cx.listener(move |this, _ev, window, cx| {
                                this.submit_ai_turn(
                                    "Continue where we left off.".to_string(),
                                    QuickAiAction::Ask,
                                    window,
                                    cx,
                                );
                                cx.notify();
                            }))
                            .into_any_element()
                    } else {
                        tinted_button("ai-panel-stop", "Stop", tokens.status_err, tokens)
                            .on_click(cx.listener(move |this, _ev, _window, cx| {
                                if let Some(sid) = active_sid {
                                    this.core.ai_control.stop_agent_turn(sid);
                                }
                                cx.notify();
                            }))
                            .into_any_element()
                    }),
            )
        })
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(9.5))
                .text_color(tokens.text_muted)
                .overflow_hidden()
                .whitespace_nowrap()
                .child(ctx_chip),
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
                            "ai-panel-composer",
                            &ws.ai_assistant.composer_field,
                            ws.ai_assistant.composer_focused,
                            Some("terminal"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.ai_assistant.composer_focused = true;
                            this.ai_assistant.approval_edit_focused = false;
                            this.ai_assistant.approval_reframe_focused = false;
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
                )
                .child(
                    icon_button("ai-panel-send", "arrow-up", tokens.cta_fg, tokens)
                        .bg(tokens.cta_bg)
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            let prompt = this.ai_assistant.composer_field.value.clone();
                            if !prompt.trim().is_empty() {
                                this.submit_ai_turn(prompt, QuickAiAction::Ask, window, cx);
                            }
                            cx.notify();
                        })),
                ),
        )
        .into_any_element()
}

fn truncate_tail(text: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= max_lines {
        return text.trim().to_string();
    }
    let skipped = lines.len() - max_lines;
    format!("… ({skipped} earlier lines)\n{}", lines[skipped..].join("\n"))
}
