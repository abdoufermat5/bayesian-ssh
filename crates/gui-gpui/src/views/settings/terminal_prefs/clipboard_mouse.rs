//! Clipboard & Mouse interaction preferences card.

use bssh_gui_core::settings_store::{Osc52Policy, RightClickAction};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::super::render_switch_row;
use super::render_selectable_card;
use crate::app::BsshWorkspace;
use crate::components::badges::{pill_chip, sculpted_card, section_eyebrow};
use crate::theme_bridge::{PaletteTokens, icon};

/// Card 1: Clipboard & Mouse interactions (right-click, OSC 52, copy/paste switches).
pub(in crate::views::settings) fn render_clipboard_mouse_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let term = &ws.core.settings.terminal;

    let mut right_click_row = div().flex().flex_row().flex_wrap().gap(px(10.0)).w_full();
    for (idx, action) in RightClickAction::ALL.into_iter().enumerate() {
        right_click_row = right_click_row.child(render_selectable_card(
            ("settings-right-click", idx),
            action.label(),
            action.summary(),
            term.right_click_action == action,
            tokens,
            cx,
            move |this| {
                this.core.settings.terminal.right_click_action = action;
                this.persist_settings();
            },
        ));
    }

    let mut osc52_row = div().flex().flex_row().flex_wrap().gap(px(10.0)).w_full();
    for (idx, policy) in Osc52Policy::ALL.into_iter().enumerate() {
        osc52_row = osc52_row.child(render_selectable_card(
            ("settings-osc52", idx),
            policy.label(),
            policy.summary(),
            term.osc52_policy == policy,
            tokens,
            cx,
            move |this| {
                this.core.settings.terminal.osc52_policy = policy;
                this.persist_settings();
            },
        ));
    }

    sculpted_card(tokens)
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
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(icon("copy", 14.0, tokens.accent_sage))
                        .child(section_eyebrow("CLIPBOARD & MOUSE", tokens)),
                )
                .child(pill_chip(
                    term.right_click_action.label(),
                    tokens.accent_sage,
                    tokens,
                )),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_secondary)
                        .child("Right-Click Action"),
                )
                .child(right_click_row)
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child("Hold Shift+Right-Click to always open the context menu."),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .pt(px(8.0))
                .border_t_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tokens.text_secondary)
                                .child("OSC 52 Remote Clipboard"),
                        )
                        .child(pill_chip(
                            term.osc52_policy.label(),
                            tokens.text_secondary,
                            tokens,
                        )),
                )
                .child(osc52_row),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .pt(px(8.0))
                .border_t_1()
                .border_color(tokens.border_subtle)
                .child(render_switch_row(
                    "term-copy-on-select",
                    "Copy on Select",
                    "Automatically copy highlighted terminal text to the clipboard.",
                    term.copy_on_select,
                    tokens,
                    cx,
                    |this| {
                        this.core.settings.terminal.copy_on_select =
                            !this.core.settings.terminal.copy_on_select;
                        this.persist_settings();
                    },
                ))
                .child(render_switch_row(
                    "term-smart-ctrl-cv",
                    "Smart Ctrl+C / Ctrl+V",
                    "Ctrl+C copies when text is selected, otherwise sends SIGINT.",
                    term.smart_ctrl_c_v,
                    tokens,
                    cx,
                    |this| {
                        this.core.settings.terminal.smart_ctrl_c_v =
                            !this.core.settings.terminal.smart_ctrl_c_v;
                        this.persist_settings();
                    },
                ))
                .child(render_switch_row(
                    "term-middle-click-paste",
                    "Middle-Click Paste",
                    "Paste clipboard contents directly when middle-clicking inside a terminal.",
                    term.middle_click_paste,
                    tokens,
                    cx,
                    |this| {
                        this.core.settings.terminal.middle_click_paste =
                            !this.core.settings.terminal.middle_click_paste;
                        this.persist_settings();
                    },
                ))
                .child(render_switch_row(
                    "term-clear-selection-copy",
                    "Clear Selection After Copy",
                    "Dismiss the active highlight immediately after copying terminal text.",
                    term.clear_selection_on_copy,
                    tokens,
                    cx,
                    |this| {
                        this.core.settings.terminal.clear_selection_on_copy =
                            !this.core.settings.terminal.clear_selection_on_copy;
                        this.persist_settings();
                    },
                ))
                .child(render_switch_row(
                    "term-confirm-multiline-paste",
                    "Confirm Multi-line Paste",
                    "Warn before pasting multi-line text directly into a live shell.",
                    term.confirm_multiline_paste,
                    tokens,
                    cx,
                    |this| {
                        this.core.settings.terminal.confirm_multiline_paste =
                            !this.core.settings.terminal.confirm_multiline_paste;
                        this.persist_settings();
                    },
                ))
                .child(render_switch_row(
                    "term-trim-trailing-newline",
                    "Trim Trailing Newline on Paste",
                    "Strip trailing line breaks from pasted text so commands do not execute immediately.",
                    term.trim_trailing_newline_on_paste,
                    tokens,
                    cx,
                    |this| {
                        this.core.settings.terminal.trim_trailing_newline_on_paste =
                            !this.core.settings.terminal.trim_trailing_newline_on_paste;
                        this.persist_settings();
                    },
                )),
        )
        .into_any_element()
}
