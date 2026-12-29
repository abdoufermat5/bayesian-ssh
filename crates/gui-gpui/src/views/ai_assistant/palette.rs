//! Compact floating Quick Inline AI Palette (`Ctrl+Shift+I` / `Cmd+Shift+I`).

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::bridge::{QUICK_ACTIONS, fallback_context_summary, format_context_chip};
use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, key_cap, pill_chip, status_dot};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, shadow_island};

/// Renders the compact floating Quick Inline AI Palette (`Ctrl+Shift+I` / `Cmd+Shift+I`).
pub fn render_ai_palette(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> Option<AnyElement> {
    if !ws.ai_palette_open {
        return None;
    }

    let hover_wash = tokens.hover_wash();
    let active_sid = ws.core.active_session_id();
    let session = ws.active_session();
    let has_selection = ws
        .ai_assistant
        .attached_selection
        .as_ref()
        .is_some_and(|(sid, txt)| active_sid == Some(*sid) && !txt.is_empty());

    let ctx_summary = active_sid
        .and_then(|sid| ws.core.ai_control.agent_session_state(sid).context_summary)
        .unwrap_or_else(|| fallback_context_summary(session.as_ref(), has_selection));
    let ctx_label = format_context_chip(&ctx_summary, has_selection);
    let provider_label = ws.core.ai_control.llm_backend_label();
    let offline = ws.core.ai_control.llm_backend.is_none();

    let mut action_row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0));
    for (idx, (action, label, icon_name)) in QUICK_ACTIONS.into_iter().enumerate() {
        let selected = ws.ai_assistant.palette_action == action;
        action_row = action_row.child(
            div()
                .id(("ai-palette-action", idx))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .h(px(26.0))
                .px(px(9.0))
                .rounded_full()
                .bg(if selected {
                    tokens.tint(tokens.ai_amber, 0.16)
                } else {
                    tokens.tint(tokens.bg_base, 0.65)
                })
                .border_1()
                .border_color(if selected {
                    tokens.tint(tokens.ai_amber, 0.44)
                } else {
                    tokens.border_subtle
                })
                .text_size(px(11.0))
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
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    this.ai_assistant.palette_action = action;
                    let prompt = this.ai_assistant.palette_field.value.clone();
                    this.submit_ai_turn(prompt, action, window, cx);
                    cx.notify();
                }))
                .child(icon(
                    icon_name,
                    11.5,
                    if selected {
                        tokens.ai_amber
                    } else {
                        tokens.text_muted
                    },
                ))
                .child(label),
        );
    }

    let sel_preview = ws
        .ai_assistant
        .attached_selection
        .as_ref()
        .filter(|(sid, _)| active_sid == Some(*sid))
        .map(|(_, text)| {
            let line_count = text.lines().count().max(1);
            let single = text.lines().next().unwrap_or("").trim();
            let snippet = if single.chars().count() > 54 {
                format!("{}…", single.chars().take(52).collect::<String>())
            } else {
                single.to_string()
            };
            format!("{line_count} ligne(s): {snippet}")
        });

    let palette = div()
        .id("ai-inline-palette")
        .occlude()
        .absolute()
        .bottom(px(86.0))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .px(px(20.0))
        .child(
            div()
                .w(px(620.0))
                .max_w_full()
                .flex()
                .flex_col()
                .gap(px(9.0))
                .p(px(13.0))
                .rounded(px(14.0))
                .bg(tokens.bg_elevated)
                .border_1()
                .border_color(tokens.tint(tokens.ai_amber, 0.36))
                .shadow(shadow_island())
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
                                .gap(px(7.0))
                                .min_w_0()
                                .child(status_dot(
                                    if offline {
                                        tokens.text_muted
                                    } else {
                                        tokens.ai_amber
                                    },
                                    6.0,
                                ))
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_primary)
                                        .child("Assistant IA"),
                                )
                                .child(pill_chip(
                                    if offline {
                                        "Mode hors-ligne".to_string()
                                    } else {
                                        provider_label
                                    },
                                    if offline {
                                        tokens.text_muted
                                    } else {
                                        tokens.ai_amber
                                    },
                                    tokens,
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .child(key_cap("Enter", tokens))
                                .child(key_cap("Esc", tokens))
                                .child(
                                    ghost_button(
                                        "ai-palette-open-panel",
                                        "Panneau",
                                        tokens.text_secondary,
                                        tokens,
                                    )
                                    .on_click(cx.listener(
                                        |this, _ev, window, cx| {
                                            this.ai_palette_open = false;
                                            this.ai_assistant.palette_focused = false;
                                            this.ai_panel_open = true;
                                            this.ai_assistant.composer_focused = true;
                                            window.focus(&this.focus_handle, cx);
                                            cx.notify();
                                        },
                                    )),
                                ),
                        ),
                )
                .child(
                    div().flex().flex_row().items_center().gap(px(8.0)).child(
                        div().flex_1().min_w_0().child(
                            render_text_field(
                                "ai-palette-input",
                                &ws.ai_assistant.palette_field,
                                ws.ai_assistant.palette_focused,
                                Some("terminal"),
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, window, cx| {
                                    this.ai_assistant.palette_focused = true;
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                },
                            )),
                        ),
                    ),
                )
                .when_some(sel_preview, |el, preview| {
                    el.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .px(px(9.0))
                            .py(px(4.5))
                            .rounded(px(7.0))
                            .bg(tokens.bg_base)
                            .border_1()
                            .border_color(tokens.border_subtle)
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.5))
                                    .text_color(tokens.accent_sage)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(preview),
                            )
                            .child(
                                div()
                                    .id("ai-palette-clear-sel")
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _ev, _window, cx| {
                                        this.ai_assistant.attached_selection = None;
                                        cx.notify();
                                    }))
                                    .child(icon("x", 11.5, tokens.text_muted)),
                            ),
                    )
                })
                .child(action_row)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .pt(px(2.0))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.0))
                                .text_color(tokens.text_muted)
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(ctx_label),
                        ),
                ),
        );

    Some(palette.into_any_element())
}
