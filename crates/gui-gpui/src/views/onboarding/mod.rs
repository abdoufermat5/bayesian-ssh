//! Dedicated 3-step Quiet-Luxury Onboarding & Setup Guide (`views/onboarding`).
//!
//! Shown automatically on first launch when the workspace has no saved hosts and setup
//! has not been completed yet, and reopenable anytime from the Workspace Switcher or Settings:
//! - Step 0: Welcome & Workspace selection/creation (real `AppConfig` environment)
//! - Step 1: Connect Fleet — 1-click `~/.ssh/config` import (real `SshConfigProvider`),
//!   add first SSH host manually, or start with local shell
//! - Step 2: Live 5-Theme Picker + Post-Quantum Enforcement Policy + Keybindings summary.

mod import_step;
mod steps;

use gpui::{AnyElement, Context, FontWeight, div, img, prelude::*, px};

use self::import_step::render_step_fleet;
use self::steps::{render_step_appearance, render_step_workspace};
use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, primary_cta_button};
use crate::components::motion::{ease_out_cubic, lerp};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, shadow_island};

const STEP_LABELS: [&str; 3] = ["Workspace", "Connect Fleet", "Appearance & PQC"];

/// Renders the animated full-stage Onboarding studio overlay when `ws.onboarding_open` is `true`.
pub fn render_onboarding(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> Option<AnyElement> {
    if !ws.onboarding_open {
        return None;
    }

    let step = ws.onboarding_step.min(2);
    let t = ease_out_cubic(ws.motion.onboarding_reveal.value);
    let slide_y = lerp(14.0, 0.0, t);
    let hover_wash = tokens.hover_wash();

    // Top stepper bar
    let mut stepper = div().flex().flex_row().items_center().gap(px(8.0));

    for (idx, label) in STEP_LABELS.iter().enumerate() {
        let is_active = idx == step;
        let is_done = idx < step;
        let step_num = format!("{}", idx + 1);
        stepper = stepper.child(
            div()
                .id(("onboarding-step-pill", idx))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(7.0))
                .h(px(28.0))
                .px(px(10.0))
                .rounded_full()
                .bg(if is_active {
                    tokens.dock_active_bg()
                } else {
                    tokens.tint(tokens.text_primary, 0.03)
                })
                .border_1()
                .border_color(if is_active {
                    tokens.tint(tokens.accent_sage, 0.48)
                } else if is_done {
                    tokens.tint(tokens.status_ok, 0.34)
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .hover(move |s| if is_active { s } else { s.bg(hover_wash) })
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    this.set_onboarding_step(idx);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(16.0))
                        .h(px(16.0))
                        .rounded_full()
                        .bg(if is_done {
                            tokens.tint(tokens.status_ok, 0.22)
                        } else if is_active {
                            tokens.tint(tokens.accent_sage, 0.24)
                        } else {
                            tokens.tint(tokens.text_muted, 0.14)
                        })
                        .font_family(FONT_MONO)
                        .text_size(px(9.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if is_done {
                            tokens.status_ok
                        } else if is_active {
                            tokens.accent_sage
                        } else {
                            tokens.text_muted
                        })
                        .child(if is_done {
                            icon("check", 10.0, tokens.status_ok).into_any_element()
                        } else {
                            step_num.into_any_element()
                        }),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(if is_active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if is_active {
                            tokens.text_primary
                        } else {
                            tokens.text_secondary
                        })
                        .whitespace_nowrap()
                        .child(*label),
                ),
        );
    }

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .px(px(24.0))
        .py(px(18.0))
        .border_b_1()
        .border_color(tokens.border_subtle)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .child(img("brand/logo.svg").size(px(30.0)).flex_shrink_0())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .child(
                            div()
                                .text_size(px(14.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_primary)
                                .child("Bayesian SSH"),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.0))
                                .text_color(tokens.accent_sage)
                                .child("SPATIAL WORKSTATION SETUP"),
                        ),
                ),
        )
        .child(stepper);

    let step_body = match step {
        0 => render_step_workspace(ws, tokens, cx),
        1 => render_step_fleet(ws, tokens, cx),
        _ => render_step_appearance(ws, tokens, cx),
    };

    let animated_body = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .px(px(24.0))
        .py(px(20.0))
        .pt(px(20.0 + slide_y))
        .opacity(t)
        .overflow_hidden()
        .child(step_body);

    let footer = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(24.0))
        .py(px(16.0))
        .border_t_1()
        .border_color(tokens.border_subtle)
        .child(
            ghost_button(
                "onboarding-skip-btn",
                "Skip setup",
                tokens.text_muted,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.complete_onboarding();
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        )
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .text_color(tokens.text_muted)
                .child(format!("Step {} of {}", step + 1, STEP_LABELS.len())),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .when(step > 0, |el| {
                    el.child(
                        ghost_button("onboarding-back-btn", "Back", tokens.text_secondary, tokens)
                            .on_click(cx.listener(|this, _ev, window, cx| {
                                this.set_onboarding_step(this.onboarding_step.saturating_sub(1));
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            })),
                    )
                })
                .child(if step < 2 {
                    primary_cta_button("onboarding-next-btn", "Continue", tokens).on_click(
                        cx.listener(|this, _ev, window, cx| {
                            if this.onboarding_step == 0 {
                                this.apply_onboarding_workspace_if_changed();
                            }
                            this.set_onboarding_step((this.onboarding_step + 1).min(2));
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        }),
                    )
                } else {
                    primary_cta_button("onboarding-finish-btn", "Enter Spatial Canvas", tokens)
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.complete_onboarding();
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        }))
                }),
        );

    let specular_rim = div()
        .mx(px(36.0))
        .h(px(1.5))
        .rounded_full()
        .bg(tokens.specular_rim())
        .flex_shrink_0();

    let modal = div()
        .id("onboarding-studio-card")
        .occlude()
        .w(px(820.0))
        .max_w(px(900.0))
        .min_h(px(510.0))
        .max_h(px(660.0))
        .flex()
        .flex_col()
        .rounded(px(22.0))
        .bg(tokens.dock_bg())
        .border_1()
        .border_color(tokens.dock_border())
        .shadow(shadow_island())
        .overflow_hidden()
        .child(specular_rim)
        .child(header)
        .child(animated_body)
        .child(footer);

    Some(
        div()
            .id("onboarding-scrim")
            .occlude()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(tokens.scrim())
            .child(modal)
            .into_any_element(),
    )
}
