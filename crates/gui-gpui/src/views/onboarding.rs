//! Dedicated 3-step Quiet-Luxury Onboarding & Setup Guide (`views/onboarding.rs`).
//!
//! Shown automatically on first launch when the workspace has no saved hosts and setup
//! has not been completed yet, and reopenable anytime from the Workspace Switcher or Settings:
//! - Step 0: Welcome & Workspace selection/creation (real `AppConfig` environment)
//! - Step 1: Connect Fleet — 1-click `~/.ssh/config` import (real `SshConfigProvider`),
//!   add first SSH host manually, or start with local shell
//! - Step 2: Live 5-Theme Picker + Post-Quantum Enforcement Policy + Keybindings summary.

use bssh_gui_core::events::ToastLevel;
use gpui::{AnyElement, Context, FontWeight, div, img, prelude::*, px, rgb};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, key_cap, pill_chip, primary_cta_button, section_eyebrow, status_dot,
};
use crate::components::motion::{ease_out_cubic, lerp};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{
    FONT_MONO, PaletteTokens, PqcPolicy, THEME_CHOICES, icon, shadow_card, shadow_island,
};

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

fn render_step_workspace(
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
                    if let Err(err) = this.core.switch_workspace(&name) {
                        this.push_toast_with_level(
                            ToastLevel::Error,
                            format!("Workspace switch failed: {err}"),
                        );
                    } else {
                        this.onboarding_workspace_field.value = name.clone();
                        this.onboarding_workspace_field.cursor = name.len();
                    }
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

fn render_step_fleet(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let (ssh_path, preview_count) = &ws.onboarding_ssh_preview;
    let host_count = ws.core.fleet.len();
    let hover_wash = tokens.hover_wash();

    let import_card = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .justify_between()
        .p(px(18.0))
        .gap(px(14.0))
        .rounded(px(16.0))
        .bg(tokens.card_bg())
        .border_1()
        .border_color(if *preview_count > 0 {
            tokens.tint(tokens.accent_sage, 0.36)
        } else {
            tokens.card_border()
        })
        .shadow(shadow_card())
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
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
                                .justify_center()
                                .w(px(32.0))
                                .h(px(32.0))
                                .rounded(px(10.0))
                                .bg(tokens.tint(tokens.accent_sage, 0.16))
                                .border_1()
                                .border_color(tokens.tint(tokens.accent_sage, 0.36))
                                .child(icon("download", 16.0, tokens.accent_sage)),
                        )
                        .child(pill_chip(
                            if *preview_count > 0 {
                                format!("{preview_count} detected")
                            } else {
                                "Not found".to_string()
                            },
                            if *preview_count > 0 {
                                tokens.status_ok
                            } else {
                                tokens.text_muted
                            },
                            tokens,
                        )),
                )
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child("Import ~/.ssh/config"),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .truncate()
                        .child(ssh_path.display().to_string()),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(tokens.text_secondary)
                        .child(
                            "Reads Host aliases, users, ports, identity keys, and ProxyJump bastions into your local workspace database.",
                        ),
                ),
        )
        .child(
            primary_cta_button(
                "onboarding-import-ssh-btn",
                if *preview_count > 0 {
                    format!("Import {preview_count} Hosts")
                } else {
                    "Retry ~/.ssh/config Scan".to_string()
                },
                tokens,
            )
            .on_click(cx.listener(|this, _ev, _window, cx| {
                this.onboarding_ssh_preview = this.core.ssh_config_preview();
                match this.core.import_ssh_config() {
                    Ok(0) => {
                        this.push_toast_with_level(
                            ToastLevel::Info,
                            "SSH config scanned: all hosts are already in this workspace",
                        );
                    }
                    Ok(n) => {
                        this.push_toast_with_level(
                            ToastLevel::Success,
                            format!("Imported {n} SSH host(s): ready in {}", this.core.active_workspace),
                        );
                    }
                    Err(err) => {
                        this.push_toast_with_level(
                            ToastLevel::Warning,
                            format!("SSH config import: {err}"),
                        );
                    }
                }
                cx.notify();
            })),
        );

    let manual_card = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .justify_between()
        .p(px(18.0))
        .gap(px(14.0))
        .rounded(px(16.0))
        .bg(tokens.card_bg())
        .border_1()
        .border_color(tokens.card_border())
        .shadow(shadow_card())
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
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
                                .justify_center()
                                .w(px(32.0))
                                .h(px(32.0))
                                .rounded(px(10.0))
                                .bg(tokens.tint(tokens.accent_steel, 0.16))
                                .border_1()
                                .border_color(tokens.tint(tokens.accent_steel, 0.36))
                                .child(icon("server", 16.0, tokens.accent_steel)),
                        )
                        .child(pill_chip(
                            format!("{host_count} saved"),
                            if host_count > 0 {
                                tokens.status_ok
                            } else {
                                tokens.text_secondary
                            },
                            tokens,
                        )),
                )
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child("Add a Host Manually"),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(tokens.text_secondary)
                        .child(
                            "Register an SSH server, bastion jump host, or tagged production target. You can also start immediately with a local GPU shell.",
                        ),
                ),
        )
        .child(
            div()
                .id("onboarding-add-manual-btn")
                .flex()
                .flex_row()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .h(px(34.0))
                .px(px(14.0))
                .rounded_full()
                .bg(tokens.bg_elevated)
                .border_1()
                .border_color(tokens.border_strong)
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tokens.text_primary)
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.open_add_host_modal();
                    cx.notify();
                }))
                .child(icon("plus", 13.0, tokens.text_primary))
                .child("Add SSH Connection"),
        );

    div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(18.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child("Populate your Live PQC Mesh"),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(tokens.text_secondary)
                        .child(
                            "Import existing SSH hosts in one click or add your first connection manually.",
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(14.0))
                .w_full()
                .child(import_card)
                .child(manual_card),
        )
        .into_any_element()
}

fn render_step_appearance(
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
        .child(shortcut_hint("^K", "Command Spotlight", tokens))
        .child(shortcut_hint("^B", "Focus Split Mode", tokens))
        .child(shortcut_hint("^T", "New Local Shell", tokens))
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
