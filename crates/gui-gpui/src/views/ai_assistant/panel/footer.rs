//! Agent panel footer with busy/paused controls, context chip, and multi-turn composer input.

use bssh_gui_core::ai_control::{QuickAiAction, SessionAgentState};
use gpui::{AnyElement, Context, div, prelude::*, px};
use uuid::Uuid;

use super::super::bridge::format_context_chip;
use crate::app::BsshWorkspace;
use crate::components::badges::{icon_button, status_dot, tinted_button};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens};

pub(super) fn render_panel_footer(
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
                            .child(div().text_size(px(10.5)).text_color(tokens.ai_amber).child(
                                if paused {
                                    "En pause (saisie humaine détectée)"
                                } else {
                                    "Agent en cours…"
                                },
                            )),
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
