//! Penpot Floating 6-Mode Pill Dock (`02.A` expanded & `02.B` auto-collapsing Focus pill).

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::status_dot;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, shadow_island};

struct DockItem {
    mode: WorkspaceMode,
    label: &'static str,
    icon_name: &'static str,
}

const DOCK_ITEMS: [DockItem; 6] = [
    DockItem {
        mode: WorkspaceMode::Canvas,
        label: "Canvas",
        icon_name: "terminal",
    },
    DockItem {
        mode: WorkspaceMode::Fleet,
        label: "Fleet",
        icon_name: "globe",
    },
    DockItem {
        mode: WorkspaceMode::Files,
        label: "Files",
        icon_name: "folder",
    },
    DockItem {
        mode: WorkspaceMode::AiJail,
        label: "AI Jail",
        icon_name: "sparkles",
    },
    DockItem {
        mode: WorkspaceMode::Trust,
        label: "Trust",
        icon_name: "shield",
    },
    DockItem {
        mode: WorkspaceMode::Replay,
        label: "Replay",
        icon_name: "play",
    },
];

/// Renders the Penpot Floating 6-Mode Pill Dock (collapses to a slim Focus pill in `02.B`).
pub fn render_dock(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let wrapper = div()
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .pt(px(4.0))
        .pb(px(12.0))
        .flex_shrink_0();

    if matches!(ws.core.mode, WorkspaceMode::Focus) && !ws.dock_hovered {
        return wrapper
            .child(
                div()
                    .id("floating-dock-collapsed")
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap(px(8.0))
                    .h(px(26.0))
                    .px(px(16.0))
                    .rounded_full()
                    .bg(tokens.dock_bg())
                    .border_1()
                    .border_color(tokens.dock_border())
                    .shadow(shadow_island())
                    .cursor_pointer()
                    .on_hover(cx.listener(|this, hovered: &bool, _window, cx| {
                        if *hovered {
                            this.dock_hovered = true;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.dock_hovered = true;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(16.0))
                            .h(px(2.5))
                            .rounded_full()
                            .bg(tokens.accent_sage)
                            .flex_shrink_0(),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(10.0))
                            .text_color(tokens.text_muted)
                            .whitespace_nowrap()
                            .child("FOCUS · Hover or ^B for Dock"),
                    ),
            )
            .into_any_element();
    }

    let pending_ai = ws
        .core
        .ai_proposals
        .iter()
        .filter(|p| p.approved.is_none())
        .count();
    let hover_wash = tokens.hover_wash();

    let mut dock = div()
        .id("floating-dock-expanded")
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .h(px(56.0))
        .px(px(10.0))
        .gap(px(6.0))
        .rounded_full()
        .bg(tokens.dock_bg())
        .border_1()
        .border_color(tokens.dock_border())
        .shadow(shadow_island())
        .on_hover(cx.listener(|this, hovered: &bool, _window, cx| {
            if !*hovered && this.dock_hovered {
                this.dock_hovered = false;
                cx.notify();
            }
        }));

    for (idx, item) in DOCK_ITEMS.iter().enumerate() {
        let mode = item.mode;
        let is_active = match mode {
            WorkspaceMode::Canvas => {
                matches!(ws.core.mode, WorkspaceMode::Canvas | WorkspaceMode::Focus)
            }
            other => ws.core.mode == other,
        };
        let is_ai = matches!(mode, WorkspaceMode::AiJail);
        let icon_color = if is_active {
            tokens.accent_sage
        } else {
            tokens.text_muted
        };
        let label_color = if is_active {
            tokens.text_primary
        } else {
            tokens.text_muted
        };

        let mut icon_slot = div()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .child(icon(item.icon_name, 15.0, icon_color));

        if is_ai && pending_ai > 0 {
            icon_slot = icon_slot.child(
                div()
                    .absolute()
                    .top(px(-1.0))
                    .right(px(-5.0))
                    .child(status_dot(tokens.ai_amber, 5.0)),
            );
        }

        dock = dock.child(
            div()
                .id(("dock-mode-btn", idx))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .w(px(82.0))
                .h(px(44.0))
                .gap(px(3.0))
                .rounded_full()
                .bg(if is_active {
                    tokens.dock_active_bg()
                } else {
                    tokens.tint(tokens.text_primary, 0.0)
                })
                .border_1()
                .border_color(if is_active {
                    tokens.dock_border()
                } else {
                    tokens.tint(tokens.text_primary, 0.0)
                })
                .cursor_pointer()
                .hover(move |s| if is_active { s } else { s.bg(hover_wash) })
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    this.core.set_mode(mode);
                    this.core.set_overlay(OverlayKind::None);
                    this.add_host_open = false;
                    this.fleet_search_focused = false;
                    this.dock_hovered = false;
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(icon_slot)
                .child(
                    div()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(label_color)
                        .whitespace_nowrap()
                        .child(item.label),
                ),
        );
    }

    wrapper.child(dock).into_any_element()
}
