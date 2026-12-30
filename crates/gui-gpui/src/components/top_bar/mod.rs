//! Penpot Top 3-Island Pill Bar (`02.A` & `02.B`) — Brand, Sessions + Spotlight, and Telemetry.

mod nav;
mod status;

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use bssh_gui_core::terminal::TerminalSessionSummary;
use gpui::{
    AnyElement, Context, Div, MouseButton, MouseDownEvent, WindowControlArea, div, prelude::*, px,
};

use self::nav::{render_island_brand, render_island_sessions};
use self::status::render_island_telemetry;
use crate::app::BsshWorkspace;
use crate::theme_bridge::{PaletteTokens, shadow_island};

/// Renders the Penpot 3-Island floating top bar (`h: 42px`, `rounded_full`).
pub fn render_top_bar(
    ws: &BsshWorkspace,
    sessions: &[TerminalSessionSummary],
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let live_count = sessions.len();

    let island_brand = render_island_brand(ws, tokens, cx);
    let island_sessions = render_island_sessions(ws, sessions, tokens, cx);
    let island_telemetry = render_island_telemetry(ws, live_count, tokens, cx);

    div()
        .id("topbar-csd-drag")
        .window_control_area(WindowControlArea::Drag)
        .w_full()
        .px(px(20.0))
        .pt(px(14.0))
        .pb(px(6.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(14.0))
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |ev: &MouseDownEvent, window, _cx| {
            if ev.click_count >= 2 {
                window.zoom_window();
            } else {
                window.start_window_move();
            }
        })
        .child(island_brand)
        .child(island_sessions)
        .child(island_telemetry)
        .into_any_element()
}

pub(super) fn reset_to_mode(this: &mut BsshWorkspace, mode: WorkspaceMode) {
    this.core.set_mode(mode);
    this.core.set_overlay(OverlayKind::None);
    this.add_host_open = false;
    this.fleet_search_focused = false;
    this.dock_hovered = false;
}

pub(super) fn island_shell(tokens: &PaletteTokens) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .h(px(42.0))
        .px(px(14.0))
        .rounded_full()
        .bg(tokens.island_bg())
        .border_1()
        .border_color(tokens.island_border())
        .shadow(shadow_island())
        .on_mouse_down(MouseButton::Left, |_ev, _window, cx| {
            cx.stop_propagation();
        })
}

pub(super) fn island_divider(tokens: &PaletteTokens) -> Div {
    div()
        .w(px(1.0))
        .h(px(18.0))
        .bg(tokens.island_border())
        .flex_shrink_0()
}
