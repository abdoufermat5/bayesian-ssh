//! Zed `agent_ui`-style collapsible right-side AI Assistant panel with Warp-style approval cards.

mod approval;
mod entries;
mod footer;
mod header;
mod model_picker;

use bssh_gui_core::ai_control::AgentEntryKind;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use self::approval::render_approval_card;
use self::entries::render_entry;
use self::footer::render_panel_footer;
use self::header::render_panel_header;
use self::model_picker::render_model_picker_popover;
use super::bridge::QUICK_ACTIONS;
use super::onboarding::render_onboarding_card;
use crate::app::BsshWorkspace;
use crate::components::badges::ghost_button;
use crate::theme_bridge::{PaletteTokens, shadow_island};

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
                if let (
                    AgentEntryKind::Notice {
                        text,
                        is_warning: true,
                    },
                    Some(err),
                ) = (&entry.kind, last_err_ref)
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

fn render_empty_thread(tokens: &PaletteTokens, cx: &mut Context<BsshWorkspace>) -> AnyElement {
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
            div().flex().flex_row().flex_wrap().gap(px(6.0)).children(
                QUICK_ACTIONS
                    .into_iter()
                    .enumerate()
                    .map(|(idx, (action, label, _))| {
                        ghost_button(
                            ("ai-empty-quick", idx),
                            label,
                            tokens.text_secondary,
                            tokens,
                        )
                        .on_click(cx.listener(
                            move |this, _ev, window, cx| {
                                this.submit_ai_turn(String::new(), action, window, cx);
                                cx.notify();
                            },
                        ))
                    }),
            ),
        )
        .into_any_element()
}
