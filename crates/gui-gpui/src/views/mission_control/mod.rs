//! Mission Control Spatial Canvas (`WorkspaceMode::Canvas` — Penpot `02.A`).
//!
//! Two-column spatial architecture powered 100% by real data and GPU `TerminalElement`:
//! - Left column (440px):
//!   - `Card-LiveTopology`: spatial PQC mesh graph of real `ws.core.topology.nodes()`
//!   - `Card-BayesianRadar`: real `ws.core.bayesian.top_predictions(5)` with saved-fleet fallback
//! - Right column (`flex_1`):
//!   - `Card-LivingTerminal`: integrated header, direct GPU `TerminalElement`, conditional
//!     Cockpit-Amber inline AI Jail gate, and SFTP quick-jump strip.

mod helpers;
mod radar_card;
mod terminal_banners;
mod terminal_card;
mod topology_card;

use bssh_gui_core::terminal::TerminalSessionSummary;
use gpui::{AnyElement, Context, div, prelude::*, px, relative};

use self::radar_card::render_bayesian_radar_card;
use self::terminal_card::render_living_terminal_card;
use self::topology_card::render_live_topology_card;
use crate::app::BsshWorkspace;
use crate::components::resize_handle::{ResizeTarget, col_resize_handle, row_resize_handle};
use crate::theme_bridge::PaletteTokens;

/// Renders the Penpot `02.A` 2-Column Mission Control Spatial Canvas with resizable splits.
pub fn render_mission_control(
    ws: &BsshWorkspace,
    sessions: &[TerminalSessionSummary],
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let left_width = ws.clamp_panel_width(ws.splits.mc_left_width, 280.0, 380.0);
    let left_column = div()
        .w(px(left_width))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .h_full()
        .min_h_0()
        .min_w(px(280.0))
        .child(
            div()
                .flex()
                .flex_col()
                .h(relative(ws.splits.mc_topology_ratio))
                .min_h(px(180.0))
                .flex_shrink_0()
                .child(render_live_topology_card(ws, sessions, tokens, cx)),
        )
        .child(row_resize_handle(
            "mc-left-row-resize",
            ResizeTarget::MissionControlLeftRow,
            ws,
            tokens,
            cx,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(140.0))
                .child(render_bayesian_radar_card(ws, tokens, cx)),
        );

    div()
        .flex()
        .flex_row()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .w_full()
        .px(px(20.0))
        .py(px(8.0))
        .child(left_column)
        .child(col_resize_handle(
            "mc-col-resize",
            ResizeTarget::MissionControlCol,
            ws,
            tokens,
            cx,
        ))
        .child(render_living_terminal_card(ws, tokens, cx))
        .into_any_element()
}
