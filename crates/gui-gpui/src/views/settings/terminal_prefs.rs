//! Terminal & Logs settings: default multiplexer mode, scrollback, and behavior toggles.

use bssh_gui_core::settings_store::DefaultMuxMode;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::render_switch_row;
use crate::app::BsshWorkspace;
use crate::components::badges::{pill_chip, sculpted_card, section_eyebrow};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

const MUX_MODES: [(DefaultMuxMode, &str, &str); 3] = [
    (
        DefaultMuxMode::None,
        "None (Plain PTY)",
        "Direct SSH shell without wrapping in a multiplexer.",
    ),
    (
        DefaultMuxMode::Tmux,
        "tmux",
        "Attach or create a remote tmux session automatically.",
    ),
    (
        DefaultMuxMode::BsshMux,
        "bssh-mux",
        "Use Bayesian SSH's native persistent session multiplexer.",
    ),
];

const SCROLLBACK_OPTIONS: [u32; 4] = [2000, 5000, 10000, 25000];

pub(super) fn render_mux_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_mux = ws.core.settings.mux_mode;
    let mut mux_row = div().flex().flex_row().flex_wrap().gap(px(10.0)).w_full();
    for (idx, (mode, label, summary)) in MUX_MODES.into_iter().enumerate() {
        let is_active = active_mux == mode;
        let hover_wash = tokens.hover_wash();
        mux_row = mux_row.child(
            div()
                .id(("settings-mux-mode", idx))
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(195.0))
                .p(px(13.0))
                .gap(px(5.0))
                .rounded(px(10.0))
                .bg(if is_active {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.bg_base, 0.50)
                })
                .border_1()
                .border_color(if is_active {
                    tokens.accent_sage
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.core.settings.mux_mode = mode;
                    this.persist_settings();
                    this.push_toast(format!("Default multiplexer set to {label}"));
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if is_active {
                                    tokens.accent_sage
                                } else {
                                    tokens.text_primary
                                })
                                .child(label),
                        )
                        .when(is_active, |el| {
                            el.child(icon("check", 12.0, tokens.accent_sage))
                        }),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child(summary),
                ),
        );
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
                        .child(icon("terminal", 14.0, tokens.accent_steel))
                        .child(section_eyebrow("DEFAULT MULTIPLEXER MODE", tokens)),
                )
                .child(pill_chip(active_mux.label(), tokens.accent_sage, tokens)),
        )
        .child(mux_row)
        .into_any_element()
}

pub(super) fn render_terminal_behavior_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let term = &ws.core.settings.terminal;
    let hover_wash = tokens.hover_wash();

    let mut scrollback_pills = div().flex().flex_row().flex_wrap().gap(px(8.0));
    for (idx, lines) in SCROLLBACK_OPTIONS.into_iter().enumerate() {
        let selected = term.scrollback_lines == lines;
        scrollback_pills = scrollback_pills.child(
            div()
                .id(("settings-scrollback", idx))
                .flex()
                .items_center()
                .h(px(28.0))
                .px(px(12.0))
                .rounded(px(7.0))
                .bg(if selected {
                    tokens.tint(tokens.accent_sage, 0.16)
                } else {
                    tokens.tint(tokens.bg_base, 0.52)
                })
                .border_1()
                .border_color(if selected {
                    tokens.tint(tokens.accent_sage, 0.44)
                } else {
                    tokens.border_subtle
                })
                .font_family(FONT_MONO)
                .text_size(px(11.5))
                .font_weight(if selected {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if selected {
                    tokens.accent_sage
                } else {
                    tokens.text_secondary
                })
                .cursor_pointer()
                .hover(move |s| if selected { s } else { s.bg(hover_wash) })
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.core.settings.terminal.scrollback_lines = lines;
                    this.persist_settings();
                    cx.notify();
                }))
                .child(format!("{lines} lines")),
        );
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
                        .child(icon("sliders", 14.0, tokens.accent_sage))
                        .child(section_eyebrow("SCROLLBACK & TERMINAL BEHAVIOR", tokens)),
                )
                .child(pill_chip(
                    format!("{} lines", term.scrollback_lines),
                    tokens.text_secondary,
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
                        .text_color(tokens.text_secondary)
                        .child("Scrollback buffer size for newly opened terminal sessions"),
                )
                .child(scrollback_pills),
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
                    "term-auto-record",
                    "Auto-Record Sessions",
                    "Record terminal sessions automatically to signed asciicast logs.",
                    term.auto_record_sessions,
                    tokens,
                    cx,
                    |this| {
                        this.core.settings.terminal.auto_record_sessions =
                            !this.core.settings.terminal.auto_record_sessions;
                        this.persist_settings();
                    },
                ))
                .child(render_switch_row(
                    "term-confirm-destructive",
                    "Confirm Destructive Actions",
                    "Require explicit confirmation for high-risk or irreversible actions.",
                    term.confirm_destructive_actions,
                    tokens,
                    cx,
                    |this| {
                        this.core.settings.terminal.confirm_destructive_actions =
                            !this.core.settings.terminal.confirm_destructive_actions;
                        this.persist_settings();
                    },
                )),
        )
        .into_any_element()
}
