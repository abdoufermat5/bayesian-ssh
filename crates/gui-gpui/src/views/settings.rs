//! Settings view (`WorkspaceMode::Settings`).
//!
//! Linear/Zed-inspired settings workspace:
//! - Live 5-Theme Picker (`Aether Night`, `Tactile Carbon`, `Atelier Porcelain`,
//!   `Obsidian Mono`, `Nordic Brass` with 4-swatch preview and active check icon)
//! - Typography & Terminal controls (Font size `11..18px`, Line height, Reduced motion,
//!   Window blur)
//! - Post-Quantum Transport Policy selector (`Prefer`, `Require`, `WarnClassical`)

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px, rgb};

use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, pill_chip, sculpted_card, section_eyebrow};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, PqcPolicy, THEME_CHOICES, icon};

/// Renders the live theme picker, typography/terminal controls, and PQC policy stage.
pub fn render_settings(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_theme = ws.core.theme;
    let effects = &ws.core.effects;

    // 5-Theme picker cards
    let mut theme_grid = div().flex().flex_row().flex_wrap().gap(px(10.0)).w_full();
    for (idx, choice) in THEME_CHOICES.iter().enumerate() {
        let is_active = choice.id == active_theme;
        let id = choice.id;
        let label = choice.label;
        let hover_wash = tokens.hover_wash();

        let mut swatches = div().flex().flex_row().items_center().gap(px(5.0));
        for hex in choice.swatches {
            swatches = swatches.child(
                div()
                    .w(px(14.0))
                    .h(px(14.0))
                    .rounded_full()
                    .bg(rgb(hex))
                    .border_1()
                    .border_color(tokens.border_strong),
            );
        }

        theme_grid = theme_grid.child(
            div()
                .id(("settings-theme", idx))
                .flex()
                .flex_col()
                .w(px(236.0))
                .p(px(14.0))
                .gap(px(9.0))
                .rounded(px(12.0))
                .bg(if is_active {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.bg_base, 0.52)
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
                    this.core.set_theme(id);
                    this.push_toast(format!("Switched live theme to {label}"));
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(swatches)
                        .child(if is_active {
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(20.0))
                                .h(px(20.0))
                                .rounded_full()
                                .bg(tokens.tint(tokens.accent_sage, 0.16))
                                .border_1()
                                .border_color(tokens.tint(tokens.accent_sage, 0.42))
                                .child(icon("check", 12.0, tokens.accent_sage))
                                .into_any_element()
                        } else {
                            div().w(px(20.0)).h(px(20.0)).into_any_element()
                        }),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child(choice.label),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(tokens.text_muted)
                        .child(choice.description),
                ),
        );
    }

    // PQC policy selector
    let mut policy_row = div().flex().flex_row().gap(px(10.0)).w_full();
    for (idx, policy) in PqcPolicy::ALL.into_iter().enumerate() {
        let is_active = ws.pqc_policy == policy;
        let hover_wash = tokens.hover_wash();
        policy_row = policy_row.child(
            div()
                .id(("settings-pqc-policy", idx))
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .p(px(14.0))
                .gap(px(6.0))
                .rounded(px(11.0))
                .bg(if is_active {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.bg_base, 0.50)
                })
                .border_1()
                .border_color(if is_active {
                    tokens.status_ok
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.pqc_policy = policy;
                    this.push_toast(format!("PQC policy set to {}", policy.label()));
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
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(icon(
                                    "shield",
                                    13.0,
                                    if is_active {
                                        tokens.status_ok
                                    } else {
                                        tokens.text_muted
                                    },
                                ))
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if is_active {
                                            tokens.status_ok
                                        } else {
                                            tokens.text_primary
                                        })
                                        .child(policy.label()),
                                ),
                        )
                        .child(if is_active {
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .px(px(7.0))
                                .py(px(2.0))
                                .rounded_full()
                                .bg(tokens.tint(tokens.status_ok, 0.14))
                                .border_1()
                                .border_color(tokens.tint(tokens.status_ok, 0.36))
                                .child(icon("check", 10.5, tokens.status_ok))
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(9.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.status_ok)
                                        .child("ACTIVE"),
                                )
                                .into_any_element()
                        } else {
                            div().into_any_element()
                        }),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(tokens.text_secondary)
                        .child(policy.summary()),
                ),
        );
    }

    div()
        .id("settings-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(18.0))
        .py(px(10.0))
        .gap(px(14.0))
        .overflow_y_scroll()
        .child(
            // Appearance / Live 5-Theme Selector
            sculpted_card(tokens)
                .flex()
                .flex_col()
                .p(px(18.0))
                .gap(px(14.0))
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
                                .child(section_eyebrow(
                                    "APPEARANCE · LIVE 5-THEME PALETTE",
                                    tokens,
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    ghost_button(
                                        "settings-open-onboarding-btn",
                                        "Setup & Import Guide",
                                        tokens.text_secondary,
                                        tokens,
                                    )
                                    .on_click(cx.listener(
                                        |this, _ev, window, cx| {
                                            this.open_onboarding();
                                            window.focus(&this.focus_handle, cx);
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(pill_chip(active_theme.label(), tokens.accent_sage, tokens)),
                        ),
                )
                .child(theme_grid),
        )
        .child(
            // Typography & Terminal Controls
            sculpted_card(tokens)
                .flex()
                .flex_col()
                .p(px(18.0))
                .gap(px(14.0))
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
                                .child(section_eyebrow("TYPOGRAPHY & TERMINAL", tokens)),
                        )
                        .child(pill_chip(FONT_MONO, tokens.text_secondary, tokens)),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(10.0))
                        .child(render_stepper_card(
                            "eff-font-size",
                            "Font Size",
                            "Monospace terminal glyph size (11–18 px)",
                            format!("{:.0} px", effects.font_size_px),
                            tokens,
                            cx,
                            |this| {
                                this.core.effects.font_size_px =
                                    (this.core.effects.font_size_px - 1.0).max(11.0);
                            },
                            |this| {
                                this.core.effects.font_size_px =
                                    (this.core.effects.font_size_px + 1.0).min(18.0);
                            },
                        ))
                        .child(render_stepper_card(
                            "eff-line-height",
                            "Line Height",
                            "Vertical row rhythm multiplier (1.15–1.80)",
                            format!("{:.2}x", effects.line_height),
                            tokens,
                            cx,
                            |this| {
                                let next =
                                    ((this.core.effects.line_height - 0.05) * 20.0).round() / 20.0;
                                this.core.effects.line_height = next.max(1.15);
                            },
                            |this| {
                                let next =
                                    ((this.core.effects.line_height + 0.05) * 20.0).round() / 20.0;
                                this.core.effects.line_height = next.min(1.80);
                            },
                        ))
                        .child(render_effect_toggle(
                            "eff-reduced-motion",
                            "Reduced Motion",
                            "Disable ambient transitions and lower animation cadence",
                            effects.reduced_motion,
                            tokens,
                            cx,
                            |this| {
                                this.core.effects.reduced_motion =
                                    !this.core.effects.reduced_motion;
                            },
                        ))
                        .child(render_effect_toggle(
                            "eff-window-blur",
                            "Compositor Blur",
                            "Enable subtle translucency behind elevated surfaces",
                            effects.window_blur,
                            tokens,
                            cx,
                            |this| {
                                this.core.effects.window_blur = !this.core.effects.window_blur;
                            },
                        )),
                ),
        )
        .child(
            // PQC Transport Policy
            sculpted_card(tokens)
                .flex()
                .flex_col()
                .p(px(18.0))
                .gap(px(14.0))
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
                                .child(icon("shield", 14.0, tokens.status_ok))
                                .child(section_eyebrow("POST-QUANTUM TRANSPORT POLICY", tokens)),
                        )
                        .child(pill_chip("mlkem768x25519-sha256", tokens.status_ok, tokens)),
                )
                .child(policy_row),
        )
        .into_any_element()
}

fn render_effect_toggle(
    id: &'static str,
    title: &'static str,
    desc: &'static str,
    enabled: bool,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
    toggle: impl Fn(&mut BsshWorkspace) + 'static,
) -> AnyElement {
    let accent = if enabled {
        tokens.status_ok
    } else {
        tokens.text_muted
    };
    let hover_wash = tokens.hover_wash();

    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .w(px(300.0))
        .p(px(13.0))
        .gap(px(12.0))
        .rounded(px(10.0))
        .bg(tokens.tint(tokens.bg_base, 0.50))
        .border_1()
        .border_color(if enabled {
            tokens.tint(tokens.status_ok, 0.36)
        } else {
            tokens.border_subtle
        })
        .cursor_pointer()
        .hover(move |s| s.bg(hover_wash))
        .on_click(cx.listener(move |this, _ev, _window, cx| {
            toggle(this);
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .min_w_0()
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child(desc),
                ),
        )
        .child(pill_chip(
            if enabled { "ON" } else { "OFF" },
            accent,
            tokens,
        ))
        .into_any_element()
}

#[expect(
    clippy::too_many_arguments,
    reason = "Settings stepper card binds label, subtitle, formatted value, and +/- handlers"
)]
fn render_stepper_card(
    id: &'static str,
    title: &'static str,
    desc: &'static str,
    value_label: String,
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
        .w(px(300.0))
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
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_primary)
                                .child(title),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.accent_sage)
                                .child(value_label),
                        ),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child(desc),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(5.0))
                .flex_shrink_0()
                .child(
                    ghost_button(format!("{id}-dec"), "-", tokens.text_primary, tokens).on_click(
                        cx.listener(move |this, _ev, _window, cx| {
                            dec(this);
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    ghost_button(format!("{id}-inc"), "+", tokens.text_primary, tokens).on_click(
                        cx.listener(move |this, _ev, _window, cx| {
                            inc(this);
                            cx.notify();
                        }),
                    ),
                ),
        )
        .into_any_element()
}
