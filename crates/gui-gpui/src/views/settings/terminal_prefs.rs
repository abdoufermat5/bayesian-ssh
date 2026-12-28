//! Terminal & Logs settings: clipboard & mouse, typography & cursor, scrollback & safety, and multiplexer defaults.

use bssh_gui_core::settings_store::{
    CursorStyleSetting, DefaultMuxMode, Osc52Policy, RightClickAction,
};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::render_switch_row;
use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, pill_chip, sculpted_card, section_eyebrow};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

const FONT_FAMILY_PRESETS: [&str; 6] = [
    "JetBrains Mono",
    "Fira Code",
    "Cascadia Code",
    "Hack",
    "MesloLGS NF",
    "monospace",
];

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

/// Card 1: Clipboard & Mouse interactions (right-click, OSC 52, copy/paste switches).
pub(super) fn render_clipboard_mouse_card(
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

/// Card 2: Typography & Cursor settings (font family presets + custom input, size/line-height, cursor).
pub(super) fn render_typography_cursor_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let term = &ws.core.settings.terminal;
    let effects = &ws.core.effects;
    let hover_wash = tokens.hover_wash();

    let active_font_label = if term.font_family.trim().is_empty() {
        FONT_MONO
    } else {
        term.font_family.trim()
    };

    let mut font_pills = div().flex().flex_row().flex_wrap().gap(px(8.0));
    for (idx, preset) in FONT_FAMILY_PRESETS.into_iter().enumerate() {
        let selected = term.font_family.trim().eq_ignore_ascii_case(preset);
        font_pills = font_pills.child(
            div()
                .id(("settings-font-preset", idx))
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
                    this.core.settings.terminal.font_family = preset.to_string();
                    this.terminal_font_field.set_value(preset);
                    this.terminal_font_focused = false;
                    this.persist_settings();
                    cx.notify();
                }))
                .child(preset),
        );
    }

    let mut cursor_pills = div().flex().flex_row().flex_wrap().gap(px(8.0));
    for (idx, style) in CursorStyleSetting::ALL.into_iter().enumerate() {
        let selected = term.cursor_style == style;
        cursor_pills = cursor_pills.child(
            div()
                .id(("settings-cursor-style", idx))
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
                    this.core.settings.terminal.cursor_style = style;
                    this.persist_settings();
                    cx.notify();
                }))
                .child(style.label()),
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
                        .child(icon("sliders", 14.0, tokens.accent_steel))
                        .child(section_eyebrow("TYPOGRAPHY & CURSOR", tokens)),
                )
                .child(pill_chip(active_font_label, tokens.text_secondary, tokens)),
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
                        .child("Font Family"),
                )
                .child(font_pills)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .pt(px(4.0))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(tokens.text_muted)
                                .child("Custom Font Family (installed system monospace name)"),
                        )
                        .child(
                            render_text_field(
                                "settings-terminal-font-family",
                                &ws.terminal_font_field,
                                ws.terminal_font_focused,
                                Some("edit"),
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, window, cx| {
                                    this.terminal_font_focused = true;
                                    this.vault_passphrase_focused = false;
                                    this.vault_secret_focused = false;
                                    this.llm_active_field = None;
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                },
                            )),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .pt(px(8.0))
                .border_t_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(10.0))
                        .w_full()
                        .child(render_metric_stepper(
                            StepperSpec {
                                id: "term-font-size",
                                title: "Font Size",
                                desc: "Monospace glyph size (9–32 px)",
                                value: format!("{:.0}px", effects.font_size_px),
                            },
                            tokens,
                            cx,
                            |this| {
                                let next = (this.core.effects.font_size_px - 1.0).clamp(9.0, 32.0);
                                this.core.effects.font_size_px = next;
                                this.core.settings.effects.font_size_px = next;
                                this.persist_settings();
                            },
                            |this| {
                                let next = (this.core.effects.font_size_px + 1.0).clamp(9.0, 32.0);
                                this.core.effects.font_size_px = next;
                                this.core.settings.effects.font_size_px = next;
                                this.persist_settings();
                            },
                        ))
                        .child(render_metric_stepper(
                            StepperSpec {
                                id: "term-line-height",
                                title: "Line Height",
                                desc: "Vertical row rhythm multiplier (1.00–2.00×)",
                                value: format!("{:.2}×", effects.line_height),
                            },
                            tokens,
                            cx,
                            |this| {
                                let next = (((this.core.effects.line_height - 0.05) * 20.0)
                                    .round()
                                    / 20.0)
                                    .clamp(1.0, 2.0);
                                this.core.effects.line_height = next;
                                this.core.settings.effects.line_height = next;
                                this.persist_settings();
                            },
                            |this| {
                                let next = (((this.core.effects.line_height + 0.05) * 20.0)
                                    .round()
                                    / 20.0)
                                    .clamp(1.0, 2.0);
                                this.core.effects.line_height = next;
                                this.core.settings.effects.line_height = next;
                                this.persist_settings();
                            },
                        )),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child("Per-session zoom: Ctrl+= / Ctrl- / Ctrl+0 or Ctrl+Wheel."),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .pt(px(8.0))
                .border_t_1()
                .border_color(tokens.border_subtle)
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
                                .child("Cursor Style"),
                        )
                        .child(cursor_pills),
                )
                .child(render_switch_row(
                    "term-cursor-blink",
                    "Cursor Blink",
                    "Animate the active terminal cursor with a steady blink cadence.",
                    term.cursor_blink,
                    tokens,
                    cx,
                    |this| {
                        this.core.settings.terminal.cursor_blink =
                            !this.core.settings.terminal.cursor_blink;
                        this.persist_settings();
                    },
                )),
        )
        .into_any_element()
}

/// Card 3: Scrollback & Safety settings.
pub(super) fn render_scrollback_safety_card(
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
pub(super) fn render_mux_card(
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

struct StepperSpec {
    id: &'static str,
    title: &'static str,
    desc: &'static str,
    value: String,
}

fn render_metric_stepper(
    spec: StepperSpec,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
    dec: impl Fn(&mut BsshWorkspace) + 'static,
    inc: impl Fn(&mut BsshWorkspace) + 'static,
) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .flex_1()
        .min_w(px(280.0))
        .p(px(13.0))
        .gap(px(12.0))
        .rounded(px(10.0))
        .bg(tokens.tint(tokens.bg_base, 0.50))
        .border_1()
        .border_color(tokens.border_subtle)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .min_w_0()
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child(spec.title),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child(spec.desc),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .flex_shrink_0()
                .child(
                    ghost_button(format!("{}-dec", spec.id), "-", tokens.text_primary, tokens)
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            dec(this);
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .min_w(px(46.0))
                        .flex()
                        .justify_center()
                        .font_family(FONT_MONO)
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.accent_sage)
                        .child(spec.value),
                )
                .child(
                    ghost_button(format!("{}-inc", spec.id), "+", tokens.text_primary, tokens)
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            inc(this);
                            cx.notify();
                        })),
                ),
        )
        .into_any_element()
}

fn render_selectable_card(
    id: (&'static str, usize),
    label: &'static str,
    summary: &'static str,
    is_active: bool,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
    on_select: impl Fn(&mut BsshWorkspace) + 'static,
) -> AnyElement {
    let hover_wash = tokens.hover_wash();
    div()
        .id(id)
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
            on_select(this);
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
        )
        .into_any_element()
}
