//! Scrollback & safety switches and default multiplexer mode selector cards.

use bssh_gui_core::settings_store::DefaultMuxMode;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::super::render_switch_row;
use super::render_selectable_card;
use crate::app::BsshWorkspace;
use crate::components::badges::{pill_chip, sculpted_card, section_eyebrow};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

const SCROLLBACK_OPTIONS: [u32; 5] = [2000, 5000, 10000, 25000, 50000];

const MUX_MODES: [(DefaultMuxMode, &str, &str); 3] = [
    (
        DefaultMuxMode::None,
        "None (Plain PTY)",
        "Direct SSH shell without wrapping in a multiplexer.",
    ),
    (
        DefaultMuxMode::Tmux,
        "tmux",
        "Attach or create a remote tmux session (falls back to plain shell if absent).",
    ),
    (
        DefaultMuxMode::BsshMux,
        "bssh-mux",
        "Use remote bssh-mux when installed (falls back to tmux, screen, or plain shell).",
    ),
];

/// Card 3: Scrollback & Safety settings.
pub(in crate::views::settings) fn render_scrollback_safety_card(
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
                    this.core.sessions.set_scrollback_lines(lines);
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
                        .child(icon("shield", 14.0, tokens.accent_sage))
                        .child(section_eyebrow("SCROLLBACK & SAFETY", tokens)),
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
                    "term-scroll-bottom-input",
                    "Scroll to Bottom on Keypress",
                    "Jump back to the live prompt automatically whenever you type into a scrolled-up terminal.",
                    term.scroll_to_bottom_on_input,
                    tokens,
                    cx,
                    |this| {
                        this.core.settings.terminal.scroll_to_bottom_on_input =
                            !this.core.settings.terminal.scroll_to_bottom_on_input;
                        this.persist_settings();
                    },
                ))
                .child(render_switch_row(
                    "term-visual-bell",
                    "Visual Bell Flash",
                    "Briefly flash the terminal border instead of emitting an audible bell.",
                    term.visual_bell,
                    tokens,
                    cx,
                    |this| {
                        this.core.settings.terminal.visual_bell =
                            !this.core.settings.terminal.visual_bell;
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

/// Card 4: Default Multiplexer Mode selector.
pub(in crate::views::settings) fn render_mux_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_mux = ws.core.settings.mux_mode;
    let mut mux_row = div().flex().flex_row().flex_wrap().gap(px(10.0)).w_full();
    for (idx, (mode, label, summary)) in MUX_MODES.into_iter().enumerate() {
        mux_row = mux_row.child(render_selectable_card(
            ("settings-mux-mode", idx),
            label,
            summary,
            active_mux == mode,
            tokens,
            cx,
            move |this| {
                this.core.settings.mux_mode = mode;
                this.persist_settings();
                this.push_toast(format!("Default multiplexer set to {label}"));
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
                        .child(icon("terminal", 14.0, tokens.accent_steel))
                        .child(section_eyebrow("DEFAULT MULTIPLEXER MODE", tokens)),
                )
                .child(pill_chip(active_mux.label(), tokens.accent_sage, tokens)),
        )
        .child(mux_row)
        .into_any_element()
}
