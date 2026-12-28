//! Typography, font family, line height, and cursor settings card.

use bssh_gui_core::settings_store::CursorStyleSetting;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::super::render_switch_row;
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

/// Card 2: Typography & Cursor settings (font family presets + custom input, size/line-height, cursor).
pub(in crate::views::settings) fn render_typography_cursor_card(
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
