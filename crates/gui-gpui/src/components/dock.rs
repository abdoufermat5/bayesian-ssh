//! Whisper-quiet 24px bottom studio status bar with crisp 12px vector SVG iconography.
//!
//! Displays active session telemetry, OSC 7 working directory, PQC posture, Broadcast / Pair Ops
//! live state, and active theme shortcut.

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use bssh_gui_core::pair_ops::PeerRole;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::pqc_badge;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, theme_label};

/// Renders the whisper-quiet 24px bottom status bar.
pub fn render_dock(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active = ws.active_session();
    let has_session = active.is_some();
    let session_title = active
        .as_ref()
        .map(|s| s.title.clone())
        .unwrap_or_else(|| "No active session".to_string());
    let cwd = active
        .as_ref()
        .and_then(|s| s.cwd.clone())
        .unwrap_or_default();
    let pqc = active.map(|s| s.pqc).unwrap_or_default();

    let pqc_pct = ws.core.pqc_summary.readiness_percent;
    let pqc_color = if pqc_pct >= 90.0 {
        tokens.status_ok
    } else if pqc_pct >= 70.0 {
        tokens.ai_amber
    } else {
        tokens.status_err
    };

    let broadcast_on = ws.core.is_broadcast_active();
    let pair_state = ws.core.pair_ops.state();
    let pair_write = pair_state
        .peers
        .iter()
        .any(|p| matches!(p.role, PeerRole::CoPilot { .. }));
    let pair_label = if pair_write {
        "Pair: Write"
    } else if pair_state.active {
        "Pair: RO"
    } else {
        "Pair"
    };
    let pair_color = if pair_write {
        tokens.ai_amber
    } else if pair_state.active {
        tokens.accent_sage
    } else {
        tokens.text_muted
    };

    let hover_wash = tokens.hover_wash();

    let mut left = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .min_w_0()
        .child(icon(
            "terminal",
            12.0,
            if has_session {
                tokens.accent_sage
            } else {
                tokens.text_muted
            },
        ))
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if has_session {
                    tokens.text_primary
                } else {
                    tokens.text_muted
                })
                .whitespace_nowrap()
                .child(session_title),
        )
        .child(pqc_badge(&pqc, tokens));

    if !cwd.is_empty() {
        left = left.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .min_w_0()
                .child(icon("folder", 11.5, tokens.text_muted))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .truncate()
                        .child(cwd),
                ),
        );
    }

    let mut right = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .flex_shrink_0();

    if broadcast_on {
        right = right.child(
            div()
                .id("status-broadcast-pill")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(tokens.tint(tokens.ai_amber, 0.14))
                .cursor_pointer()
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.core.set_broadcast_active(false);
                    cx.notify();
                }))
                .child(icon("radio", 11.5, tokens.ai_amber))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.ai_amber)
                        .child("BROADCAST"),
                ),
        );
    }

    right = right
        .child(
            div()
                .id("status-pair-btn")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.5))
                .px(px(6.0))
                .py(px(1.5))
                .rounded(px(4.0))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.add_host_open = false;
                    this.toggle_overlay(OverlayKind::PairOps);
                    cx.notify();
                }))
                .child(icon("users", 12.0, pair_color))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(pair_color)
                        .child(pair_label),
                ),
        )
        .child(
            div()
                .id("status-pqc-btn")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.5))
                .px(px(6.0))
                .py(px(1.5))
                .rounded(px(4.0))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.core.set_mode(WorkspaceMode::Trust);
                    cx.notify();
                }))
                .child(icon("shield", 12.0, pqc_color))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(tokens.text_secondary)
                        .child(format!("Fleet {pqc_pct:.0}% PQ")),
                ),
        )
        .child(
            div()
                .id("status-theme-btn")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.5))
                .px(px(6.0))
                .py(px(1.5))
                .rounded(px(4.0))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.core.set_mode(WorkspaceMode::Settings);
                    cx.notify();
                }))
                .child(icon("sliders", 12.0, tokens.text_muted))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child(theme_label(ws.core.theme)),
                ),
        );

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .w_full()
        .h(px(24.0))
        .px(px(12.0))
        .bg(tokens.bg_surface)
        .border_t_1()
        .border_color(tokens.border_subtle)
        .flex_shrink_0()
        .child(left)
        .child(right)
        .into_any_element()
}
