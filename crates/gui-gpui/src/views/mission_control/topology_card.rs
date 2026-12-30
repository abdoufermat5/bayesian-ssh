//! Left-top `Card-LiveTopology` card displaying the GPU PQC mesh topology graph.

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use bssh_gui_core::terminal::TerminalSessionSummary;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::helpers::compact_status_pill;
use crate::app::BsshWorkspace;
use crate::components::badges::section_eyebrow;
use crate::components::topology_mesh::TopologyMeshElement;
use crate::theme_bridge::{
    FONT_MONO, PaletteTokens, hex_alpha, icon, platform_shortcut, shadow_card,
};

pub(super) fn render_live_topology_card(
    ws: &BsshWorkspace,
    sessions: &[TerminalSessionSummary],
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let pq_count = ws.core.pqc_summary.pq_hosts;
    let cl_count = ws.core.pqc_summary.classical_hosts;
    let tunnel_count = ws.core.tunnels.len();
    let hover_wash = tokens.hover_wash();
    let border_strong = tokens.border_strong;

    let specular_rim = div()
        .mx(px(24.0))
        .h(px(1.5))
        .rounded_full()
        .bg(tokens.specular_rim())
        .flex_shrink_0();

    let header = div()
        .flex()
        .flex_row()
        .items_start()
        .justify_between()
        .gap(px(8.0))
        .px(px(18.0))
        .pt(px(14.0))
        .pb(px(4.0))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .min_w_0()
                .child(section_eyebrow("LIVE PQC MESH TOPOLOGY", tokens))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(tokens.text_secondary)
                        .truncate()
                        .child("ML-KEM-768+X25519 hybrid hops · click node to focus"),
                ),
        )
        .child(
            div()
                .id("mc-topo-focus-btn")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .h(px(26.0))
                .px(px(10.0))
                .rounded_full()
                .bg(tokens.tint(tokens.text_primary, 0.04))
                .border_1()
                .border_color(tokens.border_subtle)
                .cursor_pointer()
                .flex_shrink_0()
                .hover(move |s| s.bg(hover_wash).border_color(border_strong))
                .on_click(cx.listener(|this, _ev, window, cx| {
                    this.core.set_mode(WorkspaceMode::Focus);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(icon("columns", 11.5, tokens.text_primary))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_primary)
                        .whitespace_nowrap()
                        .child(platform_shortcut("Focus ⌘B", "Focus ^⇧B")),
                ),
        );

    let mesh_canvas = div().flex().flex_1().min_h_0().min_w_0().w_full().child(
        TopologyMeshElement::from_workspace(ws, sessions, *tokens, cx.entity()),
    );

    // Recessed Penpot 02.A footer pill bar inside Card-LiveTopology
    let footer_bg = if tokens.is_light() {
        tokens.bg_base
    } else {
        hex_alpha(0x0E1218, 0.96)
    };
    let footer = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .h(px(36.0))
        .mx(px(16.0))
        .mb(px(14.0))
        .px(px(10.0))
        .rounded(px(10.0))
        .bg(footer_bg)
        .border_1()
        .border_color(tokens.border_subtle)
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(compact_status_pill(
                    format!("PQ Hybrid ({pq_count})"),
                    tokens.status_ok,
                    tokens,
                ))
                .child(compact_status_pill(
                    format!("CL Legacy ({cl_count})"),
                    tokens.ai_amber,
                    tokens,
                )),
        )
        .child(
            div()
                .id("mc-topo-tunnels-btn")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.5))
                .h(px(22.0))
                .px(px(7.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.toggle_overlay(OverlayKind::Tunnels);
                    cx.notify();
                }))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_secondary)
                        .whitespace_nowrap()
                        .child(format!(
                            "{tunnel_count} {}",
                            if tunnel_count == 1 {
                                "Tunnel"
                            } else {
                                "Tunnels"
                            }
                        )),
                ),
        );

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .rounded(px(20.0))
        .bg(tokens.card_bg())
        .border_1()
        .border_color(tokens.card_border())
        .shadow(shadow_card())
        .overflow_hidden()
        .child(specular_rim)
        .child(header)
        .child(mesh_canvas)
        .child(footer)
        .into_any_element()
}
