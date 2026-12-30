//! Floating multi-environment Workspace Switcher popover anchored beneath `Island-Brand`.
//!
//! Backed by real `bayesian_ssh::config::AppConfig` isolated environments (`environments/<name>`):
//! - Lists every workspace with live saved-host count and active indicator
//! - 1-click switch reloads Fleet, Topology, Bayesian Radar, Tunnels, Snippets, and Replays
//! - Inline `+ New workspace` creator with validation
//! - Direct shortcut to open the Setup & Onboarding Guide anytime.

use bssh_gui_core::events::OverlayKind;
use gpui::{AnyElement, Context, FontWeight, MouseButton, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, pill_chip, section_eyebrow, status_dot};
use crate::components::motion::{ease_out_cubic, lerp};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, shadow_island};

/// Renders the animated floating Workspace Switcher dropdown when open or animating closed.
pub fn render_workspace_switcher(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> Option<AnyElement> {
    let raw_t = ws.motion.switcher_open.value;
    if !ws.workspace_switcher_open && raw_t <= 0.01 {
        return None;
    }

    let t = ease_out_cubic(raw_t);
    let top_offset = lerp(56.0, 66.0, t);
    let hover_wash = tokens.hover_wash();
    let border_strong = tokens.border_strong;
    let cta_hover = tokens.tint(tokens.cta_bg, 0.88);

    let mut list = div()
        .id("workspace-switcher-list")
        .flex()
        .flex_col()
        .gap(px(3.0))
        .max_h(px(230.0))
        .overflow_y_scroll()
        .px(px(8.0))
        .py(px(6.0));

    for (idx, item) in ws.core.workspaces.iter().enumerate() {
        let name = item.name.clone();
        let is_active = item.is_active;
        let count_label = format!(
            "{} {}",
            item.host_count,
            if item.host_count == 1 {
                "host"
            } else {
                "hosts"
            }
        );

        list = list.child(
            div()
                .id(("ws-switch-item", idx))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .px(px(10.0))
                .py(px(7.5))
                .rounded(px(10.0))
                .bg(if is_active {
                    tokens.dock_active_bg()
                } else {
                    tokens.tint(tokens.text_primary, 0.0)
                })
                .border_1()
                .border_color(if is_active {
                    tokens.tint(tokens.accent_sage, 0.36)
                } else {
                    tokens.tint(tokens.text_primary, 0.0)
                })
                .cursor_pointer()
                .hover(move |s| if is_active { s } else { s.bg(hover_wash) })
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    if !is_active {
                        this.request_workspace_switch(name.clone(), false);
                    } else {
                        this.close_workspace_switcher();
                    }
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .min_w_0()
                        .child(status_dot(
                            if is_active {
                                tokens.accent_sage
                            } else {
                                tokens.text_muted
                            },
                            6.0,
                        ))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.5))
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
                                .truncate()
                                .child(item.name.clone()),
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
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.0))
                                .text_color(tokens.text_muted)
                                .whitespace_nowrap()
                                .child(count_label),
                        )
                        .when(is_active, |el| {
                            el.child(icon("check", 12.5, tokens.accent_sage))
                        }),
                ),
        );
    }

    let creator = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .px(px(10.0))
        .py(px(9.0))
        .border_t_1()
        .border_color(tokens.border_subtle)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .id("ws-new-input-wrap")
                        .flex_1()
                        .min_w_0()
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.new_workspace_focused = true;
                            window.focus(&this.focus_handle, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .child(render_text_field(
                            "ws-new-name-input",
                            &ws.new_workspace_field,
                            ws.new_workspace_focused,
                            Some("plus"),
                            tokens,
                        )),
                )
                .child(
                    div()
                        .id("ws-create-submit")
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(px(30.0))
                        .px(px(11.0))
                        .rounded(px(8.0))
                        .bg(tokens.cta_bg)
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.cta_fg)
                        .cursor_pointer()
                        .flex_shrink_0()
                        .hover(move |s| s.bg(cta_hover))
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.submit_create_workspace();
                            window.focus(&this.focus_handle, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .child("Create"),
                ),
        );

    let footer = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(10.0))
        .py(px(8.0))
        .border_t_1()
        .border_color(tokens.border_subtle)
        .child(
            div()
                .id("ws-open-onboarding-btn")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .px(px(8.0))
                .py(px(4.5))
                .rounded(px(7.0))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(|this, _ev, window, cx| {
                    this.close_workspace_switcher();
                    this.open_onboarding();
                    window.focus(&this.focus_handle, cx);
                    cx.stop_propagation();
                    cx.notify();
                }))
                .child(icon("sliders", 12.0, tokens.accent_sage))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_secondary)
                        .child("Setup & Import Guide"),
                ),
        )
        .child(
            div()
                .id("ws-refresh-btn")
                .flex()
                .items_center()
                .justify_center()
                .w(px(24.0))
                .h(px(24.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(tokens.border_subtle)
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash).border_color(border_strong))
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.core.refresh_workspaces();
                    cx.stop_propagation();
                    cx.notify();
                }))
                .child(icon("refresh", 11.5, tokens.text_muted)),
        );

    // Optional cockpit-amber guardrail banner when switching would interrupt Broadcast / Pair Ops / AI Gate
    let confirm_guard = ws
        .pending_workspace_switch
        .clone()
        .map(|(target_name, create_new)| {
            let impact = ws.core.inspect_workspace_switch_impact();
            let reasons = impact.summary_reasons();
            let mut reasons_col = div().flex().flex_col().gap(px(3.0));
            for reason in reasons {
                reasons_col = reasons_col.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.text_secondary)
                        .child(format!("· {reason}")),
                );
            }
            let confirm_target = target_name.clone();
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .mx(px(10.0))
                .my(px(8.0))
                .p(px(10.0))
                .rounded(px(10.0))
                .bg(if tokens.is_light() {
                    tokens.tint(tokens.ai_amber, 0.12)
                } else {
                    tokens.tint(tokens.bg_elevated, 0.94)
                })
                .border_1()
                .border_color(tokens.tint(tokens.ai_amber, 0.42))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(icon("alert", 13.0, tokens.ai_amber))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.ai_amber)
                                .child(format!(
                                    "{} '{target_name}'?",
                                    if create_new { "Create" } else { "Switch to" }
                                )),
                        ),
                )
                .child(reasons_col)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap(px(6.0))
                        .child(
                            ghost_button(
                                "ws-confirm-cancel",
                                "Cancel",
                                tokens.text_secondary,
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, _window, cx| {
                                    this.pending_workspace_switch = None;
                                    cx.stop_propagation();
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            div()
                                .id("ws-confirm-proceed")
                                .flex()
                                .items_center()
                                .justify_center()
                                .h(px(26.0))
                                .px(px(10.0))
                                .rounded(px(7.0))
                                .bg(tokens.cta_bg)
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.cta_fg)
                                .cursor_pointer()
                                .hover(move |s| s.bg(cta_hover))
                                .on_click(cx.listener(move |this, _ev, window, cx| {
                                    this.execute_workspace_switch(&confirm_target, create_new);
                                    window.focus(&this.focus_handle, cx);
                                    cx.stop_propagation();
                                    cx.notify();
                                }))
                                .child("Switch Anyway"),
                        ),
                )
        });

    let foreign_session_count = ws
        .core
        .sessions
        .list_sessions()
        .into_iter()
        .filter(|s| s.workspace != ws.core.active_workspace)
        .count();

    let foreign_strip = (foreign_session_count > 0).then(|| {
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .px(px(10.0))
            .py(px(7.0))
            .border_t_1()
            .border_color(tokens.border_subtle)
            .bg(tokens.tint(tokens.ai_amber, 0.08))
            .child(
                div()
                    .font_family(FONT_MONO)
                    .text_size(px(10.0))
                    .text_color(tokens.ai_amber)
                    .truncate()
                    .child(format!("{foreign_session_count} live from other env")),
            )
            .child(
                div()
                    .id("ws-close-foreign-sessions")
                    .px(px(7.0))
                    .py(px(3.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(tokens.tint(tokens.ai_amber, 0.36))
                    .text_size(px(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(tokens.ai_amber)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_wash))
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.close_foreign_workspace_sessions(cx);
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .child("Close"),
            )
    });

    let popover = div()
        .id("workspace-switcher-popover")
        .occlude()
        .absolute()
        .top(px(top_offset))
        .left(px(20.0))
        .w(px(304.0))
        .flex()
        .flex_col()
        .rounded(px(16.0))
        .bg(tokens.dock_bg())
        .border_1()
        .border_color(tokens.dock_border())
        .shadow(shadow_island())
        .opacity(t)
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_ev, _window, cx| {
            cx.stop_propagation();
        })
        .on_click(cx.listener(|_this, _ev, _window, cx| {
            cx.stop_propagation();
        }))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(12.0))
                .py(px(10.0))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .child(section_eyebrow("WORKSPACES", tokens))
                .child(pill_chip(
                    format!("{} envs", ws.core.workspaces.len()),
                    tokens.text_secondary,
                    tokens,
                )),
        )
        .when_some(confirm_guard, |el, guard| el.child(guard))
        .child(list)
        .when_some(foreign_strip, |el, strip| el.child(strip))
        .child(creator)
        .child(footer);

    // Transparent backdrop closes the popover on outside click while letting keyboard focus remain crisp.
    Some(
        div()
            .id("workspace-switcher-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.close_workspace_switcher();
                this.core.set_overlay(OverlayKind::None);
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .child(popover)
            .into_any_element(),
    )
}
