//! Mission Control Spatial Canvas (`WorkspaceMode::Canvas` — Penpot `02.A`).
//!
//! Two-column spatial architecture powered 100% by real data and GPU `TerminalElement`:
//! - Left column (440px):
//!   - `Card-LiveTopology`: spatial PQC mesh graph of real `ws.core.topology.nodes()`
//!   - `Card-BayesianRadar`: real `ws.core.bayesian.top_predictions(5)` with saved-fleet fallback
//! - Right column (`flex_1`):
//!   - `Card-LivingTerminal`: integrated header, direct GPU `TerminalElement`, conditional
//!     Cockpit-Amber inline AI Jail gate, and SFTP quick-jump strip.

use bssh_gui_core::events::{OverlayKind, PqcBadge, WorkspaceMode};
use bssh_gui_core::osc::ProgressState;
use bssh_gui_core::terminal::TerminalSessionSummary;
use bssh_gui_core::topology::{NodeKind, TopologyNode};
use gpui::{AnyElement, ClipboardItem, Context, FontWeight, Rgba, div, prelude::*, px, relative};
use uuid::Uuid;

use crate::app::BsshWorkspace;
use crate::components::badges::{
    pqc_badge, primary_cta_button, risk_badge, section_eyebrow, status_dot,
};
use crate::components::terminal_element::TerminalElement;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, hex_alpha, icon, shadow_card, shadow_island};

/// Renders the Penpot `02.A` 2-Column Mission Control Spatial Canvas.
pub fn render_mission_control(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .w_full()
        .px(px(20.0))
        .py(px(8.0))
        .gap(px(18.0))
        .child(
            div()
                .w(px(440.0))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .min_h_0()
                .gap(px(14.0))
                .child(render_live_topology_card(ws, tokens, cx))
                .child(render_bayesian_radar_card(ws, tokens, cx)),
        )
        .child(render_living_terminal_card(ws, tokens, cx))
        .into_any_element()
}

fn render_live_topology_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let nodes = ws.core.topology.nodes();
    let remote_nodes: Vec<&TopologyNode> = nodes
        .iter()
        .filter(|n| n.kind != NodeKind::LocalWorkstation)
        .collect();
    let bastion_nodes: Vec<&TopologyNode> = remote_nodes
        .iter()
        .copied()
        .filter(|n| matches!(n.kind, NodeKind::Bastion | NodeKind::CloudRelay))
        .collect();
    let target_nodes: Vec<&TopologyNode> = remote_nodes
        .iter()
        .copied()
        .filter(|n| !matches!(n.kind, NodeKind::Bastion | NodeKind::CloudRelay))
        .collect();

    let active_sessions = ws.core.sessions.list_sessions();
    let pq_count = ws.core.pqc_summary.pq_hosts;
    let cl_count = ws.core.pqc_summary.classical_hosts;
    let tunnel_count = ws.core.tunnels.len();
    let hover_wash = tokens.hover_wash();
    let border_strong = tokens.border_strong;

    let header = div()
        .flex()
        .flex_row()
        .items_start()
        .justify_between()
        .gap(px(8.0))
        .px(px(16.0))
        .pt(px(14.0))
        .pb(px(8.0))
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
                        .text_size(px(10.5))
                        .text_color(tokens.text_secondary)
                        .truncate()
                        .child("ML-KEM-768+X25519 hybrid hops · click node to connect"),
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
                .bg(tokens.bg_elevated)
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
                .child(icon("columns", 12.0, tokens.text_primary))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_primary)
                        .whitespace_nowrap()
                        .child("Focus ^B"),
                ),
        );

    let local_node = div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(5.0))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .w(px(44.0))
                .h(px(44.0))
                .rounded_full()
                .bg(tokens.tint(tokens.accent_sage, 0.12))
                .border_1()
                .border_color(tokens.tint(tokens.accent_sage, 0.55))
                .child(icon("terminal", 17.0, tokens.accent_sage)),
        )
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(9.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tokens.text_secondary)
                .whitespace_nowrap()
                .child("LOCAL"),
        );

    let body = if remote_nodes.is_empty() {
        let mut dashed = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .flex_1()
            .justify_center();
        for _ in 0..7 {
            dashed = dashed.child(
                div()
                    .w(px(7.0))
                    .h(px(1.5))
                    .rounded_full()
                    .bg(tokens.border_strong),
            );
        }

        let cta_hover = tokens.tint(tokens.cta_bg, 0.88);
        div()
            .flex()
            .flex_row()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_between()
            .px(px(16.0))
            .py(px(8.0))
            .gap(px(10.0))
            .child(local_node)
            .child(dashed)
            .child(
                div()
                    .id("mc-topo-add-first-host")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(34.0))
                    .px(px(14.0))
                    .rounded_full()
                    .bg(tokens.cta_bg)
                    .border_1()
                    .border_color(tokens.tint(tokens.cta_bg, 0.96))
                    .cursor_pointer()
                    .flex_shrink_0()
                    .hover(move |s| s.bg(cta_hover))
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.open_add_host_modal();
                        cx.notify();
                    }))
                    .child(icon("plus", 13.0, tokens.cta_fg))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tokens.cta_fg)
                            .whitespace_nowrap()
                            .child("Add First Host"),
                    ),
            )
            .into_any_element()
    } else {
        let has_both_tiers = !bastion_nodes.is_empty() && !target_nodes.is_empty();
        let right_nodes = if has_both_tiers {
            target_nodes
        } else {
            remote_nodes
        };

        let mut graph_row = div()
            .flex()
            .flex_row()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .items_center()
            .px(px(16.0))
            .py(px(8.0))
            .gap(px(0.0))
            .child(local_node)
            .child(
                div()
                    .w(px(if has_both_tiers { 14.0 } else { 20.0 }))
                    .h(px(1.5))
                    .bg(tokens.tint(tokens.accent_sage, 0.50))
                    .flex_shrink_0(),
            );

        if has_both_tiers {
            let mut bastion_col = div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .flex_shrink_0()
                .max_w(px(136.0));
            for (idx, node) in bastion_nodes.iter().take(3).enumerate() {
                bastion_col = bastion_col.child(render_topology_node_pill(
                    "mc-topo-bastion",
                    idx,
                    node,
                    &active_sessions,
                    ws,
                    tokens,
                    cx,
                ));
            }
            graph_row = graph_row.child(bastion_col).child(
                div()
                    .w(px(14.0))
                    .h(px(1.5))
                    .bg(tokens.tint(tokens.accent_sage, 0.45))
                    .flex_shrink_0(),
            );
        }

        let mut right_col = div()
            .id("mc-topo-nodes-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .max_h_full()
            .gap(px(6.0))
            .overflow_y_scroll();

        for (idx, node) in right_nodes.iter().enumerate() {
            let line_color = pqc_ring_color(&node.pqc, tokens);
            right_col = right_col.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .min_w_0()
                    .w_full()
                    .child(
                        div()
                            .w(px(10.0))
                            .h(px(1.5))
                            .bg(tokens.tint(line_color, 0.45))
                            .flex_shrink_0(),
                    )
                    .child(div().flex_1().min_w_0().child(render_topology_node_pill(
                        "mc-topo-host",
                        idx,
                        node,
                        &active_sessions,
                        ws,
                        tokens,
                        cx,
                    ))),
            );
        }

        graph_row.child(right_col).into_any_element()
    };

    let footer = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(14.0))
        .py(px(10.0))
        .border_t_1()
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
                .px(px(8.0))
                .rounded_full()
                .bg(tokens.tint(tokens.text_primary, 0.04))
                .border_1()
                .border_color(tokens.border_subtle)
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash).border_color(border_strong))
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.toggle_overlay(OverlayKind::Tunnels);
                    cx.notify();
                }))
                .child(icon("zap", 11.0, tokens.accent_sage))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_secondary)
                        .whitespace_nowrap()
                        .child(format!("{tunnel_count} Tunnels")),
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
        .child(header)
        .child(body)
        .child(footer)
        .into_any_element()
}

fn render_topology_node_pill(
    id_prefix: &'static str,
    idx: usize,
    node: &TopologyNode,
    active_sessions: &[TerminalSessionSummary],
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let node_id = node.id.clone();
    let node_label = node.label.clone();
    let node_uri = node.uri.clone();
    let is_selected = ws.selected_topology_node.as_deref() == Some(node.id.as_str());
    let live_session_id = active_sessions
        .iter()
        .find(|s| s.host_uri == node.uri || s.title == node.label)
        .map(|s| s.id);
    let fleet_id = Uuid::parse_str(&node.id).ok().or_else(|| {
        ws.core
            .fleet
            .iter()
            .find(|f| f.host_uri == node.uri || f.name == node.label)
            .map(|f| f.id)
    });

    let ring_col = pqc_ring_color(&node.pqc, tokens);
    let hover_wash = tokens.hover_wash();
    let border_strong = tokens.border_strong;

    div()
        .id((id_prefix, idx))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(7.0))
        .px(px(8.0))
        .py(px(5.5))
        .rounded_full()
        .bg(if is_selected {
            tokens.bg_elevated
        } else {
            tokens.tint(tokens.bg_base, 0.55)
        })
        .border_1()
        .border_color(if is_selected {
            tokens.accent_sage
        } else {
            tokens.tint(ring_col, 0.36)
        })
        .cursor_pointer()
        .hover(move |s| s.bg(hover_wash).border_color(border_strong))
        .on_click(cx.listener(move |this, _ev, window, cx| {
            this.selected_topology_node = Some(node_id.clone());
            if let Some(fid) = fleet_id {
                match this.core.connect_fleet_item(fid) {
                    Ok(_) => {
                        window.focus(&this.focus_handle, cx);
                        this.push_toast(format!("Connected to {node_label}"));
                    }
                    Err(err) => {
                        this.push_toast(format!("Connect failed ({node_label}): {err}"));
                    }
                }
            } else if let Some(sid) = live_session_id {
                this.core.set_active_session(sid);
                window.focus(&this.focus_handle, cx);
                this.push_toast(format!("Focused session {node_label}"));
            } else {
                this.push_toast(format!("Hop node: {node_label} ({node_uri})"));
            }
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(7.0))
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(22.0))
                        .h(px(22.0))
                        .rounded_full()
                        .bg(tokens.tint(ring_col, 0.14))
                        .border_1()
                        .border_color(ring_col)
                        .flex_shrink_0()
                        .child(icon(node_icon(node.kind), 11.5, ring_col)),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .truncate()
                        .child(node.label.clone()),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .flex_shrink_0()
                .when(live_session_id.is_some(), |el| {
                    el.child(status_dot(tokens.status_ok, 5.0))
                })
                .child(pqc_badge(&node.pqc, tokens)),
        )
        .into_any_element()
}

struct RadarRowData {
    host_name: String,
    subtitle: String,
    pqc: PqcBadge,
    confidence_label: String,
    online: bool,
    fleet_id: Option<Uuid>,
}

fn render_bayesian_radar_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let predictions = ws.core.bayesian.top_predictions(5);
    let utc_clock = chrono::Utc::now().format("%H:%M UTC").to_string();

    let rows: Vec<RadarRowData> = if !predictions.is_empty() {
        predictions
            .into_iter()
            .map(|pred| {
                let matched = ws.core.fleet.iter().find(|f| {
                    f.name == pred.host_name
                        || (!pred.host_uri.is_empty() && f.host_uri == pred.host_uri)
                });
                let subtitle = matched
                    .map(|f| strip_uri_scheme(&f.host_uri))
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        let cleaned = strip_uri_scheme(&pred.host_uri);
                        (!cleaned.is_empty()).then_some(cleaned)
                    })
                    .unwrap_or(pred.reason);
                let pct = (pred.confidence * 100.0).clamp(0.0, 100.0).round() as u32;

                RadarRowData {
                    host_name: pred.host_name,
                    subtitle,
                    pqc: matched.map(|f| f.pqc.clone()).unwrap_or_default(),
                    confidence_label: format!("{pct}%"),
                    online: matched.is_none_or(|f| f.online),
                    fleet_id: matched.map(|f| f.id),
                }
            })
            .collect()
    } else {
        ws.core
            .fleet
            .iter()
            .take(5)
            .map(|item| RadarRowData {
                host_name: item.name.clone(),
                subtitle: strip_uri_scheme(&item.host_uri),
                pqc: item.pqc.clone(),
                confidence_label: "--".to_string(),
                online: item.online,
                fleet_id: Some(item.id),
            })
            .collect()
    };

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(16.0))
        .pt(px(14.0))
        .pb(px(6.0))
        .flex_shrink_0()
        .child(section_eyebrow("BAYESIAN POSTERIOR RADAR", tokens))
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .text_color(tokens.text_muted)
                .whitespace_nowrap()
                .child(utc_clock),
        );

    let wave_graphic = gpui::img("bg/bayesian-curve.svg")
        .w_full()
        .h(px(52.0))
        .object_fit(gpui::ObjectFit::Fill)
        .flex_shrink_0();

    let list_body = if rows.is_empty() {
        div()
            .id("mc-radar-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .px(px(18.0))
            .pb(px(14.0))
            .gap(px(10.0))
            .overflow_y_scroll()
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens.text_primary)
                    .child("No saved hosts yet"),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(tokens.text_secondary)
                    .child(
                        "Add your first SSH host to enable 1-click Bayesian launch predictions.",
                    ),
            )
            .child(
                primary_cta_button("mc-radar-add-conn", "+ Add Connection", tokens).on_click(
                    cx.listener(|this, _ev, _window, cx| {
                        this.open_add_host_modal();
                        cx.notify();
                    }),
                ),
            )
    } else {
        let hover_wash = tokens.hover_wash();
        let border_strong = tokens.border_strong;
        let mut scroll = div()
            .id("mc-radar-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .px(px(12.0))
            .pb(px(10.0))
            .gap(px(6.0))
            .overflow_y_scroll();

        for (idx, row) in rows.into_iter().enumerate() {
            let host_label = row.host_name.clone();
            let fleet_id = row.fleet_id;
            let dot_col = if row.online {
                tokens.accent_sage
            } else {
                tokens.text_muted
            };

            scroll = scroll.child(
                div()
                    .id(("mc-radar-row", idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .rounded(px(12.0))
                    .px(px(12.0))
                    .py(px(9.0))
                    .bg(tokens.tint(tokens.bg_base, 0.55))
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_wash).border_color(border_strong))
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        if let Some(fid) = fleet_id {
                            match this.core.connect_fleet_item(fid) {
                                Ok(_) => {
                                    window.focus(&this.focus_handle, cx);
                                    this.push_toast(format!("Connected to {host_label}"));
                                }
                                Err(err) => {
                                    this.push_toast(format!(
                                        "Connect failed ({host_label}): {err}"
                                    ));
                                }
                            }
                        } else {
                            this.core.set_mode(WorkspaceMode::Fleet);
                            this.push_toast(format!(
                                "Host '{host_label}' is not currently in saved Fleet"
                            ));
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(9.0))
                            .min_w_0()
                            .flex_1()
                            .child(status_dot(dot_col, 6.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.5))
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(tokens.text_primary)
                                            .truncate()
                                            .child(row.host_name),
                                    )
                                    .child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_size(px(10.0))
                                            .text_color(tokens.text_muted)
                                            .truncate()
                                            .child(row.subtitle),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .flex_shrink_0()
                            .child(pqc_badge(&row.pqc, tokens))
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(tokens.accent_sage)
                                    .whitespace_nowrap()
                                    .child(row.confidence_label),
                            ),
                    ),
            );
        }

        scroll
    };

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
        .child(header)
        .child(wave_graphic)
        .child(list_body)
        .into_any_element()
}

fn render_living_terminal_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_session = ws.active_session();
    let selection = active_session.as_ref().and_then(|session| {
        ws.term_selection
            .and_then(|(sid, start, end)| (sid == session.id).then_some((start, end)))
    });
    let tunnel_count = ws.core.tunnels.len();
    let hover_wash = tokens.hover_wash();
    let border_strong = tokens.border_strong;

    let (session_title, session_cwd, session_pill_label, session_pill_color) =
        match active_session.as_ref() {
            Some(session) => {
                let cwd_display = session
                    .cwd
                    .clone()
                    .unwrap_or_else(|| strip_uri_scheme(&session.host_uri));
                let (pill_label, pill_col) = session_crypto_pill(session, tokens);
                (
                    session.title.clone(),
                    Some(cwd_display),
                    pill_label,
                    pill_col,
                )
            }
            None => (
                "Living Terminal".to_string(),
                None,
                "IDLE".to_string(),
                tokens.text_muted,
            ),
        };

    let mut header_actions = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0();

    if let (Some(session), Some((start, end))) = (active_session.as_ref(), selection)
        && start != end
    {
        let sid = session.id;
        header_actions = header_actions.child(
            div()
                .id("mc-term-copy-btn")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.5))
                .h(px(26.0))
                .px(px(9.0))
                .rounded_full()
                .bg(tokens.tint(tokens.accent_sage, 0.14))
                .border_1()
                .border_color(tokens.tint(tokens.accent_sage, 0.36))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    let text = this.core.sessions.extract_text(sid, start, end);
                    if !text.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        this.push_toast("Copied terminal selection to clipboard");
                    }
                    this.term_selection = None;
                    this.selecting_terminal = None;
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(icon("copy", 11.5, tokens.accent_sage))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.accent_sage)
                        .whitespace_nowrap()
                        .child("Copy"),
                ),
        );
    }

    header_actions = header_actions
        .child(
            header_action_pill(
                "mc-term-split-btn",
                "columns",
                "Split",
                tokens.text_primary,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.focus_pane_count = 2;
                this.core.set_mode(WorkspaceMode::Focus);
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        )
        .child(
            header_action_pill(
                "mc-term-new-shell-btn",
                "plus",
                "Shell",
                tokens.text_primary,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, window, cx| {
                match this.core.sessions.open_local_shell("shell".into(), 120, 34) {
                    Ok(id) => {
                        this.core.set_active_session(id);
                        window.focus(&this.focus_handle, cx);
                    }
                    Err(err) => {
                        this.push_toast(format!("Failed to open shell: {err}"));
                    }
                }
                cx.notify();
            })),
        )
        .child(
            header_action_pill(
                "mc-term-tunnels-btn",
                "zap",
                format!("Tunnels ({tunnel_count})"),
                tokens.accent_sage,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, _window, cx| {
                this.toggle_overlay(OverlayKind::Tunnels);
                cx.notify();
            })),
        )
        .child(
            header_action_pill(
                "mc-term-snippets-btn",
                "terminal",
                "Snippets",
                tokens.text_secondary,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, _window, cx| {
                this.toggle_overlay(OverlayKind::Snippets);
                cx.notify();
            })),
        );

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .h(px(46.0))
        .px(px(16.0))
        .border_b_1()
        .border_color(tokens.border_subtle)
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .flex_1()
                .child(status_dot(
                    if active_session.is_some() {
                        tokens.accent_sage
                    } else {
                        tokens.text_muted
                    },
                    7.0,
                ))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .whitespace_nowrap()
                        .child(session_title),
                )
                .when_some(session_cwd, |el, cwd| {
                    el.child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(11.0))
                            .text_color(tokens.text_muted)
                            .truncate()
                            .child(cwd),
                    )
                })
                .child(compact_status_pill(
                    session_pill_label,
                    session_pill_color,
                    tokens,
                )),
        )
        .child(header_actions);

    let mut card = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .rounded(px(22.0))
        .bg(tokens.terminal_card_bg())
        .border_1()
        .border_color(tokens.card_border())
        .shadow(shadow_island())
        .overflow_hidden()
        .child(header);

    // Optional 2px OSC 9;4 progress bar immediately under Living Terminal header
    if let Some(ref session) = active_session
        && !matches!(session.progress.state, ProgressState::Hidden)
    {
        let prog_color = match session.progress.state {
            ProgressState::Error => tokens.status_err,
            ProgressState::Paused => tokens.ai_amber,
            ProgressState::Indeterminate => tokens.accent_steel,
            _ => tokens.accent_sage,
        };
        let frac = (session.progress.percent.unwrap_or(50).clamp(0, 100) as f32 / 100.0).max(0.06);
        card = card.child(
            div()
                .w_full()
                .h(px(2.0))
                .bg(tokens.tint(tokens.text_primary, 0.06))
                .flex_shrink_0()
                .child(div().h_full().w(relative(frac)).bg(prog_color)),
        );
    }

    // Body: direct GPU TerminalElement (zero double-header box-inside-box)
    let body = if let Some(session) = active_session {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .overflow_hidden()
            .child(TerminalElement::new(
                session.id,
                ws.core.sessions.clone(),
                ws.core.palette(),
                *tokens,
                ws.core.effects.font_size_px,
                ws.core.effects.line_height,
                true,
                selection,
                cx.entity(),
            ))
    } else {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .items_center()
            .justify_center()
            .gap(px(12.0))
            .p(px(24.0))
            .child(icon("terminal", 24.0, tokens.text_muted))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens.text_primary)
                    .child("No active terminal session"),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(tokens.text_secondary)
                    .child(
                        "Launch a local shell or click any topology node on the left to connect.",
                    ),
            )
            .child(
                primary_cta_button("mc-empty-open-shell", "Open Local Shell", tokens).on_click(
                    cx.listener(|this, _ev, window, cx| {
                        match this.core.sessions.open_local_shell("shell".into(), 120, 34) {
                            Ok(id) => {
                                this.core.set_active_session(id);
                                window.focus(&this.focus_handle, cx);
                            }
                            Err(err) => {
                                this.push_toast(format!("Failed to open shell: {err}"));
                            }
                        }
                        cx.notify();
                    }),
                ),
            )
    };
    card = card.child(body);

    // Optional inline Cockpit-Amber AI Jail proposal gate (only when a pending proposal exists)
    if let Some((proposal_idx, proposal)) = ws
        .core
        .ai_proposals
        .iter()
        .enumerate()
        .find(|(_, p)| p.approved.is_none())
    {
        let proposal_id = proposal.id;
        let cta_hover = tokens.tint(tokens.cta_bg, 0.88);
        card = card.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .mx(px(14.0))
                .mb(px(10.0))
                .px(px(14.0))
                .py(px(10.0))
                .rounded(px(14.0))
                .bg(hex_alpha(0x141311, 0.96))
                .border_1()
                .border_color(hex_alpha(0xC2995E, 0.36))
                .flex_shrink_0()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(28.0))
                                .h(px(28.0))
                                .rounded(px(8.0))
                                .bg(tokens.tint(tokens.ai_amber, 0.16))
                                .border_1()
                                .border_color(tokens.tint(tokens.ai_amber, 0.36))
                                .flex_shrink_0()
                                .child(icon("sparkles", 14.0, tokens.ai_amber)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .min_w_0()
                                .flex_1()
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(tokens.ai_amber)
                                                .whitespace_nowrap()
                                                .child(format!("AI JAIL GATE · {}", proposal.host)),
                                        )
                                        .child(risk_badge(&proposal.risk_level, tokens)),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(11.0))
                                        .text_color(tokens.text_primary)
                                        .truncate()
                                        .child(proposal.command.clone()),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .flex_shrink_0()
                        .child(
                            div()
                                .id("mc-ai-inspect-diff")
                                .flex()
                                .items_center()
                                .justify_center()
                                .h(px(28.0))
                                .px(px(10.0))
                                .rounded_full()
                                .bg(tokens.tint(tokens.ai_amber, 0.10))
                                .border_1()
                                .border_color(hex_alpha(0xC2995E, 0.36))
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tokens.ai_amber)
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_wash))
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
                                    this.selected_ai_index = proposal_idx;
                                    this.core.set_mode(WorkspaceMode::AiJail);
                                    cx.notify();
                                }))
                                .child("Inspect Diff"),
                        )
                        .child(
                            div()
                                .id("mc-ai-approve-btn")
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .h(px(28.0))
                                .px(px(11.0))
                                .rounded_full()
                                .bg(tokens.cta_bg)
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.cta_fg)
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .hover(move |s| s.bg(cta_hover))
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
                                    this.core.approve_ai_proposal(proposal_id, true);
                                    cx.notify();
                                }))
                                .child(icon("check", 12.0, tokens.cta_fg))
                                .child("Approve"),
                        ),
                ),
        );
    }

    // Subtle bottom SFTP drop / telemetry strip
    let sftp_strip = div()
        .id("mc-sftp-strip")
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .h(px(34.0))
        .mx(px(14.0))
        .mb(px(12.0))
        .px(px(12.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(tokens.border_subtle)
        .bg(tokens.tint(tokens.bg_surface, 0.35))
        .cursor_pointer()
        .flex_shrink_0()
        .hover(move |s| s.bg(hover_wash).border_color(border_strong))
        .on_click(cx.listener(|this, _ev, _window, cx| {
            this.core.set_mode(WorkspaceMode::Files);
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(7.0))
                .min_w_0()
                .child(icon("upload", 12.0, tokens.text_muted))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(tokens.text_secondary)
                        .truncate()
                        .child("Open Files (SFTP) to transfer files directly"),
                ),
        )
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(10.0))
                .text_color(tokens.text_muted)
                .whitespace_nowrap()
                .flex_shrink_0()
                .child("GPU · OSC 133"),
        );

    card.child(sftp_strip).into_any_element()
}

fn header_action_pill(
    id: &'static str,
    icon_name: &'static str,
    label: impl Into<String>,
    fg: Rgba,
    tokens: &PaletteTokens,
) -> gpui::Stateful<gpui::Div> {
    let hover_wash = tokens.hover_wash();
    let border_strong = tokens.border_strong;
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .h(px(26.0))
        .px(px(10.0))
        .rounded_full()
        .bg(tokens.tint(tokens.bg_elevated, 0.72))
        .border_1()
        .border_color(tokens.border_subtle)
        .cursor_pointer()
        .flex_shrink_0()
        .hover(move |s| s.bg(hover_wash).border_color(border_strong))
        .child(icon(icon_name, 12.0, fg))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg)
                .whitespace_nowrap()
                .child(label.into()),
        )
}

fn compact_status_pill(label: String, accent: Rgba, tokens: &PaletteTokens) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.5))
        .h(px(21.0))
        .px(px(8.0))
        .rounded_full()
        .bg(tokens.tint(accent, 0.10))
        .border_1()
        .border_color(tokens.tint(accent, 0.32))
        .font_family(FONT_MONO)
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(accent)
        .whitespace_nowrap()
        .flex_shrink_0()
        .child(status_dot(accent, 4.5))
        .child(label)
        .into_any_element()
}

fn session_crypto_pill(session: &TerminalSessionSummary, tokens: &PaletteTokens) -> (String, Rgba) {
    if session.host_uri.starts_with("local://") {
        return ("LOCAL PTY".to_string(), tokens.accent_sage);
    }
    match &session.pqc {
        PqcBadge::PostQuantum { algorithm } => {
            let label = if algorithm.is_empty()
                || algorithm.to_ascii_lowercase().contains("mlkem")
                || algorithm.to_ascii_lowercase().contains("ml-kem")
            {
                "PQ · ML-KEM-768".to_string()
            } else {
                format!("PQ · {algorithm}")
            };
            (label, tokens.status_ok)
        }
        PqcBadge::Classical { .. } => ("CL".to_string(), tokens.ai_amber),
        PqcBadge::Unknown => ("SSH".to_string(), tokens.text_muted),
    }
}

fn pqc_ring_color(pqc: &PqcBadge, tokens: &PaletteTokens) -> Rgba {
    match pqc {
        PqcBadge::PostQuantum { .. } => tokens.status_ok,
        PqcBadge::Classical { .. } => tokens.ai_amber,
        PqcBadge::Unknown => tokens.accent_steel,
    }
}

fn strip_uri_scheme(uri: &str) -> String {
    uri.split_once("://")
        .map(|(_, rest)| rest.to_string())
        .unwrap_or_else(|| uri.to_string())
}

fn node_icon(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::LocalWorkstation => "terminal",
        NodeKind::Bastion => "shield",
        NodeKind::CloudRelay => "globe",
        NodeKind::SshHost
        | NodeKind::ProxmoxNode
        | NodeKind::ProxmoxLxc
        | NodeKind::ProxmoxVm
        | NodeKind::VmwareHost
        | NodeKind::VmwareVm
        | NodeKind::K8sCluster
        | NodeKind::K8sPod
        | NodeKind::DockerContainer => "server",
    }
}
