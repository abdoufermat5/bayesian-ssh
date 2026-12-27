//! Unified 42px studio header bar — clean navigation, command palette trigger, and utilities.
//!
//! Zero floating-island collisions, zero hidden-dock focus traps, zero ASCII placeholder icons.

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{key_cap, status_dot};
use crate::theme_bridge::{FONT_MONO, PaletteTokens};

struct NavItem {
    mode: WorkspaceMode,
    label: &'static str,
}

const NAV_ITEMS: [NavItem; 7] = [
    NavItem {
        mode: WorkspaceMode::Focus,
        label: "Terminal",
    },
    NavItem {
        mode: WorkspaceMode::Canvas,
        label: "Topology",
    },
    NavItem {
        mode: WorkspaceMode::Fleet,
        label: "Fleet",
    },
    NavItem {
        mode: WorkspaceMode::Files,
        label: "Files",
    },
    NavItem {
        mode: WorkspaceMode::Trust,
        label: "Trust",
    },
    NavItem {
        mode: WorkspaceMode::AiJail,
        label: "AI",
    },
    NavItem {
        mode: WorkspaceMode::Replay,
        label: "Replay",
    },
];

/// Renders the single-row 42px studio top bar.
pub fn render_top_bar(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let pending_ai = ws
        .core
        .ai_proposals
        .iter()
        .filter(|p| p.approved.is_none())
        .count();
    let active_tunnels = ws.core.tunnels.iter().filter(|t| t.active).count();
    let tunnels_open = matches!(ws.core.overlay, OverlayKind::Tunnels);
    let snippets_open = matches!(ws.core.overlay, OverlayKind::Snippets);
    let settings_active = matches!(ws.core.mode, WorkspaceMode::Settings);
    let hover_wash = tokens.hover_wash();

    // Left: Brand + flat workspace navigation
    let mut nav = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .flex_shrink_0();

    for (idx, item) in NAV_ITEMS.iter().enumerate() {
        let is_active = ws.core.mode == item.mode;
        let mode = item.mode;
        let is_ai = matches!(mode, WorkspaceMode::AiJail);

        let mut btn = div()
            .id(("topbar-nav", idx))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .h(px(28.0))
            .px(px(9.0))
            .rounded(px(6.0))
            .bg(if is_active {
                tokens.bg_elevated
            } else {
                tokens.tint(tokens.text_primary, 0.0)
            })
            .border_1()
            .border_color(if is_active {
                tokens.border_strong
            } else {
                tokens.tint(tokens.text_primary, 0.0)
            })
            .cursor_pointer()
            .hover(move |s| if is_active { s } else { s.bg(hover_wash) })
            .on_click(cx.listener(move |this, _ev, window, cx| {
                this.core.set_mode(mode);
                this.core.set_overlay(OverlayKind::None);
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .child(
                div()
                    .text_size(px(12.0))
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
                    .child(item.label),
            );

        if is_ai && pending_ai > 0 {
            btn = btn.child(
                div()
                    .px(px(4.5))
                    .py(px(0.5))
                    .rounded_full()
                    .bg(tokens.tint(tokens.ai_amber, 0.18))
                    .font_family(FONT_MONO)
                    .text_size(px(9.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens.ai_amber)
                    .child(format!("{pending_ai}")),
            );
        }

        nav = nav.child(btn);
    }

    let left = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .flex_shrink_0()
        .child(
            div()
                .id("brand-home")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(7.0))
                .cursor_pointer()
                .on_click(cx.listener(|this, _ev, window, cx| {
                    this.core.set_mode(WorkspaceMode::Focus);
                    this.core.set_overlay(OverlayKind::None);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(bayesian_mark(tokens))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .whitespace_nowrap()
                        .child("bssh"),
                ),
        )
        .child(div().w(px(1.0)).h(px(16.0)).bg(tokens.border_subtle))
        .child(nav);

    // Center: quiet recessed command palette bar
    let center = div()
        .id("spotlight-trigger")
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .flex_1()
        .max_w(px(340.0))
        .min_w(px(170.0))
        .h(px(28.0))
        .px(px(10.0))
        .rounded(px(7.0))
        .bg(tokens.bg_base)
        .border_1()
        .border_color(if matches!(ws.core.overlay, OverlayKind::Spotlight) {
            tokens.accent_sage
        } else {
            tokens.border_subtle
        })
        .cursor_pointer()
        .hover(move |s| s.bg(hover_wash))
        .on_click(cx.listener(|this, _ev, window, cx| {
            this.toggle_overlay(OverlayKind::Spotlight);
            window.focus(&this.focus_handle, cx);
            cx.notify();
        }))
        .child(
            div()
                .text_size(px(11.5))
                .text_color(tokens.text_muted)
                .truncate()
                .child("Search hosts or commands..."),
        )
        .child(key_cap("^K", tokens));

    // Right: compact actions
    let right = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0()
        .child(
            div()
                .id("topbar-new-shell")
                .flex()
                .items_center()
                .gap(px(5.0))
                .h(px(28.0))
                .px(px(10.0))
                .rounded(px(6.0))
                .bg(tokens.cta_bg)
                .cursor_pointer()
                .on_click(cx.listener(|this, _ev, window, cx| {
                    match this.core.spawn_local_shell("shell") {
                        Ok(_) => {
                            this.core.set_overlay(OverlayKind::None);
                            window.focus(&this.focus_handle, cx);
                        }
                        Err(err) => {
                            this.push_toast(format!("Failed to open shell: {err}"));
                        }
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.cta_fg)
                        .whitespace_nowrap()
                        .child("+ Shell"),
                ),
        )
        .child(
            header_util_btn(
                "topbar-tunnels",
                format!("Tunnels ({active_tunnels})"),
                tunnels_open,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.toggle_overlay(OverlayKind::Tunnels);
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        )
        .child(
            header_util_btn("topbar-snippets", "Snippets", snippets_open, tokens).on_click(
                cx.listener(|this, _ev, window, cx| {
                    this.toggle_overlay(OverlayKind::Snippets);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }),
            ),
        )
        .child(
            header_util_btn("topbar-settings", "Settings", settings_active, tokens).on_click(
                cx.listener(|this, _ev, window, cx| {
                    this.core.set_mode(WorkspaceMode::Settings);
                    this.core.set_overlay(OverlayKind::None);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }),
            ),
        );

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .w_full()
        .h(px(42.0))
        .px(px(14.0))
        .gap(px(12.0))
        .bg(tokens.bg_surface)
        .border_b_1()
        .border_color(tokens.border_subtle)
        .flex_shrink_0()
        .child(left)
        .child(center)
        .child(right)
        .into_any_element()
}

fn header_util_btn(
    id: &'static str,
    label: impl Into<String>,
    active: bool,
    tokens: &PaletteTokens,
) -> gpui::Stateful<gpui::Div> {
    let hover_wash = tokens.hover_wash();
    div()
        .id(id)
        .flex()
        .items_center()
        .h(px(28.0))
        .px(px(8.0))
        .rounded(px(6.0))
        .bg(if active {
            tokens.bg_elevated
        } else {
            tokens.tint(tokens.text_primary, 0.0)
        })
        .border_1()
        .border_color(if active {
            tokens.border_strong
        } else {
            tokens.tint(tokens.text_primary, 0.0)
        })
        .cursor_pointer()
        .hover(move |s| s.bg(hover_wash))
        .child(
            div()
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if active {
                    tokens.text_primary
                } else {
                    tokens.text_secondary
                })
                .whitespace_nowrap()
                .child(label.into()),
        )
}

fn bayesian_mark(tokens: &PaletteTokens) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .w(px(20.0))
        .h(px(20.0))
        .rounded(px(5.0))
        .bg(tokens.tint(tokens.accent_sage, 0.14))
        .border_1()
        .border_color(tokens.tint(tokens.accent_sage, 0.34))
        .child(status_dot(tokens.accent_sage, 6.0))
}
