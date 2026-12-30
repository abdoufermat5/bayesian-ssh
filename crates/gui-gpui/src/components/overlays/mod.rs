//! Floating workstation overlays: Command Palette (`^K`), Add/Edit Connection dialog,
//! Live Tunnels drawer, Snippets CRUD drawer, Pair Ops E2E room modal,
//! Keyboard Shortcuts reference, and Destructive Action Confirmation modal.

mod confirm_modal;
mod host_modal;
mod pair_modal;
mod shortcuts_modal;
mod snippets_drawer;
mod spotlight;
mod tunnels_drawer;

use bssh_gui_core::events::OverlayKind;
use gpui::{AnyElement, Context, Div, MouseButton, div, prelude::*, px, relative};

use crate::app::BsshWorkspace;
use crate::components::motion::{ease_out_cubic, lerp};
use crate::theme_bridge::{PaletteTokens, shadow_island};

pub use confirm_modal::{PendingConfirmAction, render_confirm_modal};
pub use host_modal::render_add_host_modal;
pub(crate) use spotlight::{collect_spotlight_entries, execute_spotlight_entry};

/// Renders whichever floating overlay is currently active, or `None`.
pub fn render_active_overlay(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> Option<AnyElement> {
    let dialog = match ws.core.overlay {
        OverlayKind::None => return None,
        OverlayKind::Spotlight => spotlight::render_spotlight_modal(ws, tokens, cx),
        OverlayKind::Tunnels => tunnels_drawer::render_tunnels_drawer(ws, tokens, cx),
        OverlayKind::Snippets => snippets_drawer::render_snippets_drawer(ws, tokens, cx),
        OverlayKind::PairOps => pair_modal::render_pair_ops_modal(ws, tokens, cx),
        OverlayKind::Shortcuts => shortcuts_modal::render_shortcuts_modal(ws, tokens, cx),
    };

    let t = ease_out_cubic(ws.motion.overlay_reveal.value);
    let slide_y = lerp(12.0, 0.0, t);

    Some(
        div()
            .id("overlay-scrim")
            .occlude()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .pt(px(slide_y))
            .opacity(t)
            .bg(tokens.scrim())
            .on_click(cx.listener(|this, _ev, _window, cx| {
                this.core.set_overlay(OverlayKind::None);
                cx.notify();
            }))
            .child(dialog)
            .into_any_element(),
    )
}

/// Shared elevated glass card wrapper used by all workstation overlays.
pub(super) fn overlay_card(tokens: &PaletteTokens, width_px: f32) -> Div {
    div()
        .occlude()
        .flex()
        .flex_col()
        .w(px(width_px))
        .max_w(relative(0.94))
        .max_h(relative(0.88))
        .rounded(px(14.0))
        .bg(tokens.bg_elevated)
        .border_1()
        .border_color(tokens.border_strong)
        .shadow(shadow_island())
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_ev, _window, cx| {
            cx.stop_propagation();
        })
        .on_mouse_down(MouseButton::Right, |_ev, _window, cx| {
            cx.stop_propagation();
        })
}
