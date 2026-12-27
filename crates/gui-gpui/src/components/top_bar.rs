//! Unified 40px studio header bar — Zed / Linear grade navigation, command palette trigger,
//! and quick workstation actions with crisp vector SVG iconography.

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{icon_button, key_cap, status_dot};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

struct NavItem {
    mode: WorkspaceMode,
    label: &'static str,
    icon_name: &'static str,
}

const NAV_ITEMS: [NavItem; 7] = [
    NavItem {
        mode: WorkspaceMode::Focus,
        label: "Terminal",
        icon_name: "terminal",
    },
    NavItem {
        mode: WorkspaceMode::Canvas,
        label: "Topology",
        icon_name: "network",
    },
    NavItem {
        mode: WorkspaceMode::Fleet,
        label: "Fleet",
        icon_name: "server",
    },
    NavItem {
        mode: WorkspaceMode::Files,
        label: "Files",
        icon_name: "folder",
    },
    NavItem {
        mode: WorkspaceMode::Trust,
        label: "Trust",
        icon_name: "shield",
    },
    NavItem {
        mode: WorkspaceMode::AiJail,
        label: "AI",
        icon_name: "sparkles",
    },
    NavItem {
        mode: WorkspaceMode::Replay,
        label: "Replay",
        icon_name: "play",
    },
];

/// Renders the single-row 40px studio top bar.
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
    let sidebar_open = ws.sidebar_open;
    let hover_wash = tokens.hover_wash();

    // Left: Sidebar toggle + Brand mark + flat workspace navigation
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
        let item_fg = if is_active {
            tokens.text_primary
        } else {
            tokens.text_secondary
        };
        let icon_fg = if is_active {
            tokens.accent_sage
        } else {
            tokens.text_muted
        };

        let mut btn = div()
            .id(("topbar-nav", idx))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .h(px(26.0))
            .px(px(8.0))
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
                this.fleet_search_focused = false;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .child(icon(item.icon_name, 13.0, icon_fg))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(if is_active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(item_fg)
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
        .gap(px(8.0))
        .flex_shrink_0()
        .child(
            icon_button(
                "topbar-sidebar-toggle",
                "sidebar",
                if sidebar_open {
                    tokens.text_primary
                } else {
                    tokens.text_secondary
                },
                tokens,
            )
            .when(sidebar_open, |el| {
                el.bg(tokens.bg_elevated).border_color(tokens.border_subtle)
            })
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.sidebar_open = !this.sidebar_open;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        )
        .child(
            div()
                .id("brand-home")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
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

    // Center: quiet recessed Command Palette pill
    let center = div()
        .id("spotlight-trigger")
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .flex_1()
        .max_w(px(280.0))
        .min_w(px(150.0))
        .h(px(26.0))
        .px(px(9.0))
        .gap(px(6.0))
        .rounded(px(6.0))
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
            this.add_host_open = false;
            this.toggle_overlay(OverlayKind::Spotlight);
            window.focus(&this.focus_handle, cx);
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .min_w_0()
                .child(icon("search", 13.0, tokens.text_muted))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(tokens.text_muted)
                        .truncate()
                        .child("Search hosts..."),
                ),
        )
        .child(key_cap("^K", tokens));

    // Right: + Shell primary CTA, + Host ghost button, Tunnels, Snippets, Settings icon
    let right = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .flex_shrink_0()
        .child(
            div()
                .id("topbar-new-shell")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .h(px(26.0))
                .px(px(9.0))
                .rounded(px(6.0))
                .bg(tokens.cta_bg)
                .cursor_pointer()
                .on_click(cx.listener(|this, _ev, window, cx| {
                    match this.core.spawn_local_shell("shell") {
                        Ok(_) => {
                            this.core.set_overlay(OverlayKind::None);
                            this.add_host_open = false;
                            window.focus(&this.focus_handle, cx);
                        }
                        Err(err) => {
                            this.push_toast(format!("Failed to open shell: {err}"));
                        }
                    }
                    cx.notify();
                }))
                .child(icon("plus", 13.0, tokens.cta_fg))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.cta_fg)
                        .whitespace_nowrap()
                        .child("Shell"),
                ),
        )
        .child(
            div()
                .id("topbar-new-host")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.5))
                .h(px(26.0))
                .px(px(8.0))
                .rounded(px(6.0))
                .bg(if ws.add_host_open {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.text_primary, 0.04)
                })
                .border_1()
                .border_color(if ws.add_host_open {
                    tokens.accent_sage
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(|this, _ev, window, cx| {
                    this.open_add_host_modal();
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(icon("plus", 12.0, tokens.text_secondary))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_primary)
                        .whitespace_nowrap()
                        .child("Host"),
                ),
        )
        .child(div().w(px(1.0)).h(px(16.0)).bg(tokens.border_subtle))
        .child(
            header_util_btn(
                "topbar-tunnels",
                "Tunnels",
                active_tunnels,
                tunnels_open,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.add_host_open = false;
                this.toggle_overlay(OverlayKind::Tunnels);
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        )
        .child(
            header_util_btn("topbar-snippets", "Snippets", 0, snippets_open, tokens).on_click(
                cx.listener(|this, _ev, window, cx| {
                    this.add_host_open = false;
                    this.toggle_overlay(OverlayKind::Snippets);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }),
            ),
        )
        .child(
            icon_button(
                "topbar-settings",
                "settings",
                if settings_active {
                    tokens.accent_sage
                } else {
                    tokens.text_secondary
                },
                tokens,
            )
            .when(settings_active, |el| {
                el.bg(tokens.bg_elevated).border_color(tokens.border_strong)
            })
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.core.set_mode(WorkspaceMode::Settings);
                this.core.set_overlay(OverlayKind::None);
                this.add_host_open = false;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        );

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .w_full()
        .h(px(40.0))
        .px(px(12.0))
        .gap(px(10.0))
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
    label: &'static str,
    badge_count: usize,
    active: bool,
    tokens: &PaletteTokens,
) -> gpui::Stateful<gpui::Div> {
    let hover_wash = tokens.hover_wash();
    let mut btn = div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .h(px(26.0))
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
                .child(label),
        );

    if badge_count > 0 {
        btn = btn.child(status_dot(tokens.status_ok, 5.0)).child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tokens.text_muted)
                .child(format!("{badge_count}")),
        );
    }

    btn
}

fn bayesian_mark(tokens: &PaletteTokens) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .w(px(22.0))
        .h(px(22.0))
        .rounded(px(5.0))
        .bg(tokens.tint(tokens.accent_sage, 0.14))
        .border_1()
        .border_color(tokens.tint(tokens.accent_sage, 0.34))
        .child(icon("terminal", 13.0, tokens.accent_sage))
}
