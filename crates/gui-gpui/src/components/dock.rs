//! Adaptive 6-Mode Floating Dock (Penpot Pages 02–07).
//!
//! - In non-Focus modes: renders the centered glass pill with `Canvas`, `Fleet`, `Files`,
//!   `AI Jail`, `Trust`, `Replay`, plus a quick `Focus` toggle.
//! - In `WorkspaceMode::Focus`: collapses into a quiet minimal Focus Pill; clicking expands
//!   back to the Spatial Canvas.

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{key_cap, pqc_badge, status_dot};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, shadow_island};

struct DockItem {
    mode: WorkspaceMode,
    label: &'static str,
    shortcut: &'static str,
}

const DOCK_ITEMS: [DockItem; 6] = [
    DockItem {
        mode: WorkspaceMode::Canvas,
        label: "Canvas",
        shortcut: "^1",
    },
    DockItem {
        mode: WorkspaceMode::Fleet,
        label: "Fleet",
        shortcut: "^2",
    },
    DockItem {
        mode: WorkspaceMode::Files,
        label: "Files",
        shortcut: "^3",
    },
    DockItem {
        mode: WorkspaceMode::AiJail,
        label: "AI Jail",
        shortcut: "^4",
    },
    DockItem {
        mode: WorkspaceMode::Trust,
        label: "Trust",
        shortcut: "^5",
    },
    DockItem {
        mode: WorkspaceMode::Replay,
        label: "Replay",
        shortcut: "^6",
    },
];

/// Renders the bottom centered adaptive dock or collapsed Focus pill.
pub fn render_dock(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let content = if matches!(ws.core.mode, WorkspaceMode::Focus) {
        render_collapsed_focus_pill(ws, tokens, cx)
    } else {
        render_expanded_dock(ws, tokens, cx)
    };

    div()
        .flex()
        .items_center()
        .justify_center()
        .w_full()
        .px(px(16.0))
        .pb(px(12.0))
        .pt(px(4.0))
        .flex_shrink_0()
        .child(content)
        .into_any_element()
}

fn render_collapsed_focus_pill(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_session = ws.active_session();
    let title = active_session
        .as_ref()
        .map(|s| s.title.clone())
        .unwrap_or_else(|| "Terminal Focus".to_string());
    let badge = active_session.map(|s| s.pqc).unwrap_or_default();
    let panes = ws.focus_pane_count;
    let hover_wash = tokens.hover_wash();

    div()
        .id("collapsed-focus-dock")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .h(px(34.0))
        .px(px(12.0))
        .rounded_full()
        .bg(tokens.bg_glass)
        .border_1()
        .border_color(tokens.border_strong)
        .shadow(shadow_island())
        .cursor_pointer()
        .hover(move |s| s.bg(hover_wash))
        .on_click(cx.listener(|this, _ev, _window, cx| {
            this.core.set_mode(WorkspaceMode::Canvas);
            cx.notify();
        }))
        .child(status_dot(tokens.accent_sage, 6.0))
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tokens.text_primary)
                .whitespace_nowrap()
                .child(title),
        )
        .child(pqc_badge(&badge, tokens))
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(10.0))
                .text_color(tokens.text_muted)
                .whitespace_nowrap()
                .child(format!("{panes} pane{}", if panes == 1 { "" } else { "s" })),
        )
        .child(div().w(px(1.0)).h(px(14.0)).bg(tokens.border_subtle))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tokens.text_secondary)
                .whitespace_nowrap()
                .child("Expand Dock"),
        )
        .into_any_element()
}

fn render_expanded_dock(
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
    let mut dock = div()
        .flex()
        .flex_row()
        .items_center()
        .h(px(46.0))
        .px(px(6.0))
        .gap(px(4.0))
        .rounded(px(16.0))
        .bg(tokens.bg_glass)
        .border_1()
        .border_color(tokens.border_subtle)
        .shadow(shadow_island());

    for (idx, item) in DOCK_ITEMS.iter().enumerate() {
        let is_active = ws.core.mode == item.mode;
        let is_ai = matches!(item.mode, WorkspaceMode::AiJail);
        let bg = if is_active {
            tokens.cta_bg
        } else {
            tokens.tint(tokens.text_primary, 0.0)
        };
        let fg = if is_active {
            tokens.cta_fg
        } else {
            tokens.text_secondary
        };
        let hover_bg = if is_active {
            tokens.cta_bg
        } else {
            tokens.hover_wash()
        };
        let mode = item.mode;

        let mut btn = div()
            .id(("dock-mode", idx))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .h(px(34.0))
            .px(px(11.0))
            .rounded(px(11.0))
            .bg(bg)
            .border_1()
            .border_color(if is_active {
                tokens.tint(tokens.cta_bg, 0.95)
            } else {
                tokens.tint(tokens.text_primary, 0.0)
            })
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                this.core.set_mode(mode);
                this.core.set_overlay(OverlayKind::None);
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
                    .text_color(fg)
                    .whitespace_nowrap()
                    .child(item.label),
            );

        if is_ai && pending_ai > 0 {
            btn = btn.child(
                div()
                    .px(px(5.0))
                    .py(px(1.0))
                    .rounded_full()
                    .bg(if is_active {
                        tokens.tint(tokens.cta_fg, 0.16)
                    } else {
                        tokens.tint(tokens.ai_amber, 0.20)
                    })
                    .font_family(FONT_MONO)
                    .text_size(px(9.5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(if is_active {
                        tokens.cta_fg
                    } else {
                        tokens.ai_amber
                    })
                    .child(format!("{pending_ai}")),
            );
        } else if !is_active {
            btn = btn.child(key_cap(item.shortcut, tokens));
        }

        dock = dock.child(btn);
    }

    let hover_wash = tokens.hover_wash();
    dock = dock
        .child(
            div()
                .w(px(1.0))
                .h(px(20.0))
                .mx(px(4.0))
                .bg(tokens.border_subtle),
        )
        .child(
            div()
                .id("dock-focus-toggle")
                .flex()
                .items_center()
                .gap(px(5.0))
                .h(px(34.0))
                .px(px(11.0))
                .rounded(px(11.0))
                .bg(tokens.tint(tokens.accent_sage, 0.12))
                .border_1()
                .border_color(tokens.tint(tokens.accent_sage, 0.30))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.core.set_mode(WorkspaceMode::Focus);
                    this.core.set_overlay(OverlayKind::None);
                    cx.notify();
                }))
                .child(status_dot(tokens.accent_sage, 5.5))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.accent_sage)
                        .whitespace_nowrap()
                        .child("Focus"),
                ),
        );

    dock.into_any_element()
}
