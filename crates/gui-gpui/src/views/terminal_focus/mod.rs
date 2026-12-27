//! Full-Bleed Multi-Split Terminal workspace (`WorkspaceMode::Focus` — Penpot `02.B`).
//!
//! Sleek 34px inline session strip (`Map ^B`, session tabs, `+` shell, `1P | 2P | 3P`,
//! utility overlays, `Find`, `REC`, `Broadcast`) + asymmetric Penpot `02.B` GPU terminal grid.

mod grid;
mod strips;
mod tab_bar;

use gpui::{AnyElement, Context, div, prelude::*, px};

use self::grid::render_pane_grid;
use self::strips::{
    render_broadcast_strip, render_divergence_banner, render_find_strip, render_osc_command_strip,
    render_pair_ops_strip,
};
use self::tab_bar::render_session_tab_bar;
use crate::app::BsshWorkspace;
use crate::theme_bridge::PaletteTokens;

/// Renders the Penpot `02.B` Full-Bleed Multi-Split Terminal workspace.
pub fn render_terminal_focus(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_id = ws.core.active_session_id();
    let mut stage = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .w_full()
        .px(px(20.0))
        .py(px(8.0))
        .gap(px(10.0));

    // Top sleek 34px inline session & layout strip
    stage = stage.child(render_session_tab_bar(ws, tokens, cx));

    // Inline terminal find bar — shown when Find is toggled ON
    if ws.term_find_open {
        stage = stage.child(render_find_strip(ws, active_id, tokens, cx));
    }

    // Contextual Broadcast bar & Divergence banner — ONLY shown when Broadcast is toggled ON
    if ws.core.is_broadcast_active() {
        stage = stage.child(render_broadcast_strip(ws, tokens, cx));
        if let Some(diff) = ws.core.broadcast.compute_diff()
            && diff.divergent_count > 0
        {
            stage = stage.child(render_divergence_banner(
                diff.baseline_label,
                diff.divergent_count,
                tokens,
                cx,
            ));
        }
    }

    // Contextual Pair Ops bar — ONLY shown when a Pair Ops room is active
    if ws.core.pair_ops.state().active {
        stage = stage.child(render_pair_ops_strip(ws, tokens, cx));
    }

    // Asymmetric Penpot 02.B GPU terminal pane grid
    stage = stage.child(render_pane_grid(ws, tokens, cx));

    // Compact OSC 133 last command bar with Copy Cmd / Copy Out actions
    let last_cmd = active_id.and_then(|sid| {
        ws.core.last_command_block(sid).or_else(|| {
            ws.core
                .sessions
                .list_sessions()
                .into_iter()
                .find(|s| s.id == sid)
                .and_then(|s| s.last_error_block)
        })
    });
    if let Some(cmd) = last_cmd {
        stage = stage.child(render_osc_command_strip(&cmd, tokens, cx));
    }

    stage.into_any_element()
}
