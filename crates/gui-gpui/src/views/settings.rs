//! Settings view (`WorkspaceMode::Settings`, Penpot 06.C).
//!
//! Features:
//! - Live 5-Theme Picker (`Aether Night`, `Tactile Carbon`, `Atelier Porcelain`,
//!   `Obsidian Mono`, `Nordic Brass` with 4-dot color swatches)
//! - GPU Effect toggles (Window Blur, Reduced Motion, Aurora Opacity, Font Size)
//! - PQC Policy selector (`Prefer`, `Require`, `WarnClassical`)

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px, rgb};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, sculpted_card, section_eyebrow, status_dot,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, PqcPolicy, THEME_CHOICES};

/// Renders the live theme picker, GPU effects, and PQC policy stage.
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
                    tokens.tint(tokens.bg_base, 0.50)
                })
                .border_1()
                .border_color(if is_active {
                    tokens.accent_sage
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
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
                            status_dot(tokens.accent_sage, 7.0).into_any_element()
                        } else {
                            div().into_any_element()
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
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child(choice.description),
                ),
        );
    }

    // PQC policy selector
    let mut policy_row = div().flex().flex_row().gap(px(10.0)).w_full();
    for (idx, policy) in PqcPolicy::ALL.into_iter().enumerate() {
        let is_active = ws.pqc_policy == policy;
        policy_row = policy_row.child(
            div()
                .id(("settings-pqc-policy", idx))
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .p(px(13.0))
                .gap(px(5.0))
                .rounded(px(11.0))
                .bg(if is_active {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.bg_base, 0.48)
                })
                .border_1()
                .border_color(if is_active {
                    tokens.status_ok
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.pqc_policy = policy;
                    this.push_toast(format!("PQC policy set to {}", policy.label()));
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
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
                        )
                        .child(if is_active {
                            pill_chip("ACTIVE", tokens.status_ok, tokens).into_any_element()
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
        .px(px(14.0))
        .py(px(6.0))
        .gap(px(12.0))
        .overflow_y_scroll()
        .child(
            sculpted_card(tokens)
                .flex()
                .flex_col()
                .p(px(16.0))
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(section_eyebrow("LIVE 5-THEME PALETTE PICKER", tokens))
                        .child(pill_chip("Zero violet/pink", tokens.accent_sage, tokens)),
                )
                .child(theme_grid),
        )
        .child(
            sculpted_card(tokens)
                .flex()
                .flex_col()
                .p(px(16.0))
                .gap(px(12.0))
                .child(section_eyebrow(
                    "GPU COMPOSITOR & TYPOGRAPHY EFFECTS",
                    tokens,
                ))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(10.0))
                        .child(render_effect_toggle(
                            "eff-window-blur",
                            "Window Blur",
                            "Whole-window compositor blur behind sculpted glass islands",
                            effects.window_blur,
                            tokens,
                            cx,
                            |this| {
                                this.core.effects.window_blur = !this.core.effects.window_blur;
                            },
                        ))
                        .child(render_effect_toggle(
                            "eff-reduced-motion",
                            "Reduced Motion",
                            "Minimize transition and aurora animation cadence",
                            effects.reduced_motion,
                            tokens,
                            cx,
                            |this| {
                                this.core.effects.reduced_motion =
                                    !this.core.effects.reduced_motion;
                            },
                        ))
                        .child(render_stepper_card(
                            "eff-aurora",
                            "Aurora Opacity",
                            format!("{:.0}%", effects.aurora_opacity * 100.0),
                            tokens,
                            cx,
                            |this| {
                                this.core.effects.aurora_opacity =
                                    (this.core.effects.aurora_opacity - 0.05).max(0.0);
                            },
                            |this| {
                                this.core.effects.aurora_opacity =
                                    (this.core.effects.aurora_opacity + 0.05).min(0.45);
                            },
                        ))
                        .child(render_stepper_card(
                            "eff-font-size",
                            "Terminal Font Size",
                            format!("{:.0} px", effects.font_size_px),
                            tokens,
                            cx,
                            |this| {
                                this.core.effects.font_size_px =
                                    (this.core.effects.font_size_px - 1.0).max(10.0);
                            },
                            |this| {
                                this.core.effects.font_size_px =
                                    (this.core.effects.font_size_px + 1.0).min(20.0);
                            },
                        )),
                ),
        )
        .child(
            sculpted_card(tokens)
                .flex()
                .flex_col()
                .p(px(16.0))
                .gap(px(12.0))
                .child(section_eyebrow("POST-QUANTUM HANDSHAKE POLICY", tokens))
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

    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .w(px(290.0))
        .p(px(12.0))
        .gap(px(10.0))
        .rounded(px(10.0))
        .bg(tokens.tint(tokens.bg_base, 0.48))
        .border_1()
        .border_color(if enabled {
            tokens.tint(tokens.status_ok, 0.36)
        } else {
            tokens.border_subtle
        })
        .cursor_pointer()
        .on_click(cx.listener(move |this, _ev, _window, cx| {
            toggle(this);
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .min_w_0()
                .child(
                    div()
                        .text_size(px(12.0))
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

fn render_stepper_card(
    id: &'static str,
    title: &'static str,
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
        .w(px(250.0))
        .p(px(12.0))
        .rounded(px(10.0))
        .bg(tokens.tint(tokens.bg_base, 0.48))
        .border_1()
        .border_color(tokens.border_subtle)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child(title),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(tokens.accent_sage)
                        .child(value_label),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(5.0))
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
