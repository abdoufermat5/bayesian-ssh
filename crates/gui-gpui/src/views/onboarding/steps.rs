//! Workspace selection (step 0) and appearance / PQC policy (step 2) onboarding steps.

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px, rgb};

use crate::app::BsshWorkspace;
use crate::components::badges::{key_cap, pill_chip, section_eyebrow, status_dot};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{
    FONT_MONO, PaletteTokens, PqcPolicy, THEME_CHOICES, icon, platform_shortcut, shadow_card,
};

pub(super) fn render_step_workspace(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let cards: [(&str, &str, &str); 3] = [
        (
            "shield",
            "Post-Quantum Mesh",
            "Verifies ML-KEM-768 + X25519 hybrid handshakes across jump hops.",
        ),
        (
            "network",
            "Bayesian Radar",
            "Predicts your next SSH target locally from session context — zero cloud.",
        ),
        (
            "sliders",
            "Isolated Workspaces",
            "Separate SQLite databases, keys, and PQC policies per environment.",
        ),
    ];

    let mut features = div().flex().flex_row().gap(px(10.0)).w_full();
    for (icon_name, title, desc) in cards {
        features = features.child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .p(px(14.0))
                .gap(px(7.0))
                .rounded(px(14.0))
                .bg(tokens.tint(tokens.bg_base, 0.55))
                .border_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(8.0))
                        .bg(tokens.tint(tokens.accent_sage, 0.14))
                        .border_1()
                        .border_color(tokens.tint(tokens.accent_sage, 0.34))
                        .child(icon(icon_name, 14.0, tokens.accent_sage)),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(tokens.text_secondary)
                        .child(desc),
                ),
        );
    }

    let hover_wash = tokens.hover_wash();
    let mut existing_chips = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_wrap();
    for (idx, item) in ws.core.workspaces.iter().enumerate() {
        let name = item.name.clone();
        let active = item.is_active;
        existing_chips = existing_chips.child(
            div()
                .id(("onboard-ws-chip", idx))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .h(px(26.0))
                .px(px(10.0))
                .rounded_full()
                .bg(if active {
                    tokens.dock_active_bg()
                } else {
                    tokens.tint(tokens.bg_base, 0.5)
                })
                .border_1()
                .border_color(if active {
                    tokens.tint(tokens.accent_sage, 0.45)
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .hover(move |s| if active { s } else { s.bg(hover_wash) })
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.execute_workspace_switch(&name, false);
                    cx.notify();
                }))
                .child(status_dot(
                    if active {
                        tokens.accent_sage
                    } else {
                        tokens.text_muted
                    },
                    5.5,
                ))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .text_color(if active {
                            tokens.text_primary
                        } else {
                            tokens.text_secondary
                        })
                        .child(item.name.clone()),
                ),
        );
    }

    div()
        .flex()
        .flex_col()
        .gap(px(18.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(px(20.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child("Welcome to your SSH spatial cockpit"),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(tokens.text_secondary)
                        .child(
                            "Configure an isolated workspace environment, import your existing SSH hosts, and choose your visual theme.",
                        ),
                ),
        )
        .child(features)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .p(px(16.0))
                .rounded(px(16.0))
                .bg(tokens.card_bg())
                .border_1()
                .border_color(tokens.card_border())
                .shadow(shadow_card())
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(section_eyebrow("ACTIVE WORKSPACE ENVIRONMENT", tokens))
                        .child(pill_chip(
                            format!("Active: {}", ws.core.active_workspace),
                            tokens.accent_sage,
                            tokens,
                        )),
                )
                .child(
                    div()
                        .id("onboard-ws-field-wrap")
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.onboarding_ws_focused = true;
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        }))
                        .child(render_text_field(
                            "onboard-ws-input",
                            &ws.onboarding_workspace_field,
                            ws.onboarding_ws_focused,
                            Some("globe"),
                            tokens,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(existing_chips)
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(tokens.text_muted)
                                .child("Type a new name (e.g. prod-eu) to create on Continue"),
                        ),
                ),
        )
        .into_any_element()
}

pub(super) fn render_step_appearance(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_theme = ws.core.theme;
    let hover_wash = tokens.hover_wash();

    let mut theme_row = div().flex().flex_row().gap(px(8.0)).w_full();
    for (idx, choice) in THEME_CHOICES.iter().enumerate() {
        let is_active = choice.id == active_theme;
        let id = choice.id;
        let mut swatches = div().flex().flex_row().items_center().gap(px(4.0));
        for hex in choice.swatches {
            swatches = swatches.child(
                div()
                    .w(px(11.0))
                    .h(px(11.0))
                    .rounded_full()
                    .bg(rgb(hex))
                    .border_1()
                    .border_color(tokens.border_strong),
            );
        }

        theme_row = theme_row.child(
            div()
                .id(("onboard-theme-card", idx))
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .p(px(11.0))
                .gap(px(7.0))
                .rounded(px(12.0))
                .bg(if is_active {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.bg_base, 0.55)
                })
                .border_1()
                .border_color(if is_active {
                    tokens.accent_sage
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .hover(move |s| if is_active { s } else { s.bg(hover_wash) })
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.core.set_theme(id);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(swatches)
                        .when(is_active, |el| {
                            el.child(icon("check", 12.0, tokens.accent_sage))
                        }),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .truncate()
                        .child(choice.label),
                ),
        );
    }

    let mut policy_row = div().flex().flex_row().gap(px(8.0)).w_full();
    for (idx, policy) in PqcPolicy::ALL.into_iter().enumerate() {
        let is_active = ws.pqc_policy == policy;
        policy_row = policy_row.child(
            div()
                .id(("onboard-pqc-policy", idx))
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .p(px(11.0))
                .gap(px(4.0))
                .rounded(px(12.0))
                .bg(if is_active {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.bg_base, 0.55)
                })
                .border_1()
                .border_color(if is_active {
                    tokens.accent_sage
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .hover(move |s| if is_active { s } else { s.bg(hover_wash) })
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.pqc_policy = policy;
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
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if is_active {
                                    tokens.accent_sage
                                } else {
                                    tokens.text_primary
                                })
                                .child(policy.label()),
                        )
                        .when(is_active, |el| {
                            el.child(icon("check", 11.5, tokens.accent_sage))
                        }),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.text_secondary)
                        .child(policy.summary()),
                ),
        );
    }

    let shortcuts = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(14.0))
        .py(px(10.0))
        .rounded(px(12.0))
        .bg(tokens.tint(tokens.bg_base, 0.52))
        .border_1()
        .border_color(tokens.border_subtle)
        .child(shortcut_hint(
            platform_shortcut("⌘K", "^⇧P"),
            "Command Spotlight",
            tokens,
        ))
        .child(shortcut_hint(
            platform_shortcut("⌘B", "^⇧B"),
            "Focus Split Mode",
            tokens,
        ))
        .child(shortcut_hint(
            platform_shortcut("⌘T", "^⇧T"),
            "New Local Shell",
            tokens,
        ))
        .child(shortcut_hint("Hover", "Bottom Mode Dock", tokens));

    div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(section_eyebrow("CHOOSE LIVE THEME", tokens))
                .child(theme_row),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(section_eyebrow("POST-QUANTUM TRANSPORT POLICY", tokens))
                .child(policy_row),
        )
        .child(shortcuts)
        .into_any_element()
}

fn shortcut_hint(key: &'static str, label: &'static str, tokens: &PaletteTokens) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(key_cap(key, tokens))
        .child(
            div()
                .text_size(px(10.5))
                .text_color(tokens.text_secondary)
                .whitespace_nowrap()
                .child(label),
        )
        .into_any_element()
}
