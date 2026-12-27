//! Topology & Mission Control view (`WorkspaceMode::Canvas`).
//!
//! 100% real data:
//! - Renders ONLY real nodes & edges from `ws.core.topology.nodes()` and `edges()`
//! - Click-to-connect on any saved host node, hop routes computed from the real graph
//! - Honest empty state when no remote hosts exist yet (with `+ Add Connection` CTA)
//! - Right sidebar displays real `ws.core.bayesian.top_predictions(4)` (or honest training prompt)
//! - Bottom embedded GPU terminal renders ONLY when `ws.active_session()` is `Some(session)`

use std::collections::HashMap;

use bssh_gui_core::events::WorkspaceMode;
use bssh_gui_core::topology::{NodeKind, TopologyNode};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px, relative};
use uuid::Uuid;

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, pqc_badge, primary_cta_button, sculpted_card, section_eyebrow,
    source_badge, status_dot, tinted_button,
};
use crate::components::terminal_pane::{TerminalPaneSpec, render_terminal_pane};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

/// Renders the Topology Canvas, Bayesian Radar sidebar, and optional embedded terminal.
pub fn render_mission_control(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_session = ws.active_session();

    let mut root = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(16.0))
        .py(px(8.0))
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_h_0()
                .gap(px(12.0))
                .child(render_topology_canvas(ws, tokens, cx))
                .child(render_bayesian_radar(ws, tokens, cx)),
        );

    if let Some(session) = active_session {
        let selection = ws
            .term_selection
            .and_then(|(sid, start, end)| (sid == session.id).then_some((start, end)));
        root = root.child(
            div()
                .h(px(230.0))
                .w_full()
                .flex_shrink_0()
                .child(render_terminal_pane(
                    TerminalPaneSpec {
                        id_prefix: "mc-term",
                        session_id: session.id,
                        title: session.title.clone(),
                        route: session.host_uri.clone(),
                        pqc: session.pqc.clone(),
                        font_size: ws.core.effects.font_size_px,
                        line_height: ws.core.effects.line_height,
                        focused: true,
                        sessions: ws.core.sessions.clone(),
                        palette: ws.core.palette(),
                        selection,
                        progress: Some(session.progress),
                        last_command: session.last_error_block.clone(),
                    },
                    tokens,
                    cx,
                )),
        );
    }

    root.into_any_element()
}

fn render_topology_canvas(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let wire_mode = ws.wire_route_mode;
    let selected_node = ws.selected_topology_node.clone();
    let nodes = ws.core.topology.nodes();
    let edges = ws.core.topology.edges();

    let remote_nodes: Vec<&TopologyNode> = nodes
        .iter()
        .filter(|n| n.kind != NodeKind::LocalWorkstation)
        .collect();
    let edge_count = edges.len();
    let pq_edges = edges.iter().filter(|e| e.pqc.is_pq()).count();

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(14.0))
        .py(px(10.0))
        .border_b_1()
        .border_color(tokens.border_subtle)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(icon("network", 14.0, tokens.accent_sage))
                .child(section_eyebrow("TOPOLOGY GRAPH", tokens))
                .child(pill_chip(
                    if edge_count == 0 {
                        format!("{} node(s)", nodes.len())
                    } else {
                        format!("{pq_edges}/{edge_count} PQ routes")
                    },
                    if pq_edges > 0 {
                        tokens.status_ok
                    } else {
                        tokens.text_secondary
                    },
                    tokens,
                )),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .when(!remote_nodes.is_empty(), |el| {
                    el.child(
                        tinted_button(
                            "topo-wire-route-btn",
                            if wire_mode {
                                "Wiring Mode ON"
                            } else {
                                "Wire Route"
                            },
                            if wire_mode {
                                tokens.accent_steel
                            } else {
                                tokens.accent_sage
                            },
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.wire_route_mode = !this.wire_route_mode;
                            cx.notify();
                        })),
                    )
                })
                .child(
                    ghost_button(
                        "topo-open-fleet-btn",
                        "Fleet",
                        tokens.text_secondary,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.core.set_mode(WorkspaceMode::Fleet);
                        cx.notify();
                    })),
                ),
        );

    if remote_nodes.is_empty() {
        return sculpted_card(tokens)
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .p(px(28.0))
                    .gap(px(14.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(48.0))
                            .h(px(48.0))
                            .rounded(px(14.0))
                            .bg(tokens.tint(tokens.accent_sage, 0.12))
                            .border_1()
                            .border_color(tokens.tint(tokens.accent_sage, 0.30))
                            .child(icon("network", 22.0, tokens.accent_sage)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .text_size(px(14.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(tokens.text_primary)
                                    .child("No remote hosts mapped yet"),
                            )
                            .child(
                                div()
                                    .max_w(px(420.0))
                                    .text_size(px(12.0))
                                    .text_color(tokens.text_secondary)
                                    .child(
                                        "Add SSH hosts, jump bastions, or tunnels to visualize your live hop graph and launch connections directly from topology cards.",
                                    ),
                            ),
                    )
                    .child(
                        primary_cta_button("topo-add-conn-btn", "+ Add Connection", tokens)
                            .on_click(cx.listener(|this, _ev, _window, cx| {
                                this.open_add_host_modal();
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element();
    }

    let label_by_id: HashMap<&str, &str> = nodes
        .iter()
        .map(|n| (n.id.as_str(), n.label.as_str()))
        .collect();

    // Real nodes grid
    let mut nodes_grid = div().flex().flex_row().flex_wrap().gap(px(9.0)).w_full();
    for (idx, node) in remote_nodes.iter().enumerate() {
        let is_selected = selected_node.as_deref() == Some(node.id.as_str());
        let node_id = node.id.clone();
        let node_label = node.label.clone();
        let node_uri = node.uri.clone();
        let fleet_id = Uuid::parse_str(&node.id).ok().or_else(|| {
            ws.core
                .fleet
                .iter()
                .find(|f| f.host_uri == node.uri || f.name == node.label)
                .map(|f| f.id)
        });
        let hop_chain = ws.core.topology.route_chain_to(&node.id);
        let route_summary = if hop_chain.len() >= 2 {
            hop_chain
                .iter()
                .map(|id| label_by_id.get(id.as_str()).copied().unwrap_or(id.as_str()))
                .collect::<Vec<_>>()
                .join(" -> ")
        } else {
            node.uri.clone()
        };
        let icon_name = node_icon(node.kind);
        let hover_wash = tokens.hover_wash();

        nodes_grid = nodes_grid.child(
            div()
                .id(("topo-real-node", idx))
                .flex()
                .flex_col()
                .w(px(232.0))
                .p(px(11.0))
                .gap(px(6.0))
                .rounded(px(10.0))
                .bg(if is_selected {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.bg_base, 0.52)
                })
                .border_1()
                .border_color(if is_selected {
                    tokens.accent_sage
                } else if wire_mode {
                    tokens.tint(tokens.accent_steel, 0.44)
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    this.selected_topology_node = Some(node_id.clone());
                    if this.wire_route_mode {
                        this.wire_route_mode = false;
                        this.push_toast(format!("Selected route endpoint: {node_label}"));
                    } else if let Some(fid) = fleet_id {
                        match this.core.connect_fleet_item(fid) {
                            Ok(_) => {
                                window.focus(&this.focus_handle, cx);
                                this.push_toast(format!("Connected to {node_label}"));
                            }
                            Err(err) => {
                                this.push_toast(format!("Connect failed ({node_label}): {err}"));
                            }
                        }
                    } else {
                        this.push_toast(format!(
                            "Selected topology node: {node_label} ({node_uri})"
                        ));
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(icon(icon_name, 13.0, tokens.accent_sage))
                                .child(source_badge(node.kind.badge(), tokens)),
                        )
                        .child(pqc_badge(&node.pqc, tokens)),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .truncate()
                        .child(node.label.clone()),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(tokens.text_muted)
                        .truncate()
                        .child(route_summary),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.0))
                                .text_color(tokens.text_secondary)
                                .truncate()
                                .child(
                                    node.latency_ms
                                        .map(|ms| format!("{ms} ms"))
                                        .unwrap_or_else(|| node.uri.clone()),
                                ),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(9.5))
                                .text_color(if wire_mode {
                                    tokens.accent_steel
                                } else if fleet_id.is_some() {
                                    tokens.accent_sage
                                } else {
                                    tokens.text_muted
                                })
                                .whitespace_nowrap()
                                .child(if wire_mode {
                                    "+ Wire"
                                } else if fleet_id.is_some() {
                                    "Connect"
                                } else {
                                    "Hop"
                                }),
                        ),
                ),
        );
    }

    // Real edges / routes list
    let mut routes_list = div().flex().flex_col().gap(px(5.0)).w_full();
    for edge in edges {
        let from_label = label_by_id
            .get(edge.from.as_str())
            .copied()
            .unwrap_or(edge.from.as_str());
        let to_label = label_by_id
            .get(edge.to.as_str())
            .copied()
            .unwrap_or(edge.to.as_str());
        routes_list = routes_list.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(10.0))
                .py(px(6.5))
                .rounded(px(8.0))
                .bg(tokens.tint(tokens.bg_base, 0.46))
                .border_1()
                .border_color(tokens.border_subtle)
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(7.0))
                        .min_w_0()
                        .child(icon("chevron-right", 12.0, tokens.accent_sage))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.0))
                                .text_color(tokens.text_primary)
                                .truncate()
                                .child(format!("{from_label} -> {to_label}")),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .flex_shrink_0()
                        .when_some(edge.tunnel_spec.clone(), |el, spec| {
                            el.child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.0))
                                    .text_color(tokens.text_muted)
                                    .child(spec),
                            )
                        })
                        .child(pill_chip(edge.kind.label(), tokens.accent_steel, tokens))
                        .child(pqc_badge(&edge.pqc, tokens)),
                ),
        );
    }

    let mut scroll_body = div()
        .id("topology-canvas-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(14.0))
        .gap(px(12.0))
        .overflow_y_scroll()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(section_eyebrow("MAPPED HOSTS · CLICK TO CONNECT", tokens))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(tokens.text_muted)
                        .child(format!("{} remote host(s)", remote_nodes.len())),
                ),
        )
        .child(nodes_grid);

    if !edges.is_empty() {
        scroll_body = scroll_body
            .child(section_eyebrow("ACTIVE HOP ROUTES & TUNNELS", tokens))
            .child(routes_list);
    }

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .child(header)
        .child(scroll_body)
        .into_any_element()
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

fn render_bayesian_radar(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let predictions = ws.core.bayesian.top_predictions(4);

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(14.0))
        .py(px(10.0))
        .border_b_1()
        .border_color(tokens.border_subtle)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(icon("zap", 13.5, tokens.accent_sage))
                .child(section_eyebrow("BAYESIAN RADAR", tokens)),
        )
        .child(if let Some(top) = predictions.first() {
            let pct = (top.confidence * 100.0).clamp(0.0, 100.0).round() as u32;
            pill_chip(format!("{pct}% match"), tokens.accent_sage, tokens)
        } else {
            pill_chip("Untrained", tokens.text_muted, tokens)
        });

    let Some(top) = predictions.first() else {
        return sculpted_card(tokens)
            .flex()
            .flex_col()
            .w(px(310.0))
            .flex_shrink_0()
            .min_h_0()
            .overflow_hidden()
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .p(px(22.0))
                    .gap(px(10.0))
                    .child(icon("zap", 20.0, tokens.text_muted))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tokens.text_primary)
                            .child("Connect to hosts to train Bayesian predictions"),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(tokens.text_secondary)
                            .child(
                                "As you connect across time-of-day windows, the local posterior model predicts your next host, tunnel, and working directory.",
                            ),
                    ),
            )
            .into_any_element();
    };

    let confidence = (top.confidence * 100.0).clamp(0.0, 100.0).round() as u32;
    let launch_host = top.host_name.clone();
    let launch_fleet_id = ws
        .core
        .fleet
        .iter()
        .find(|f| {
            f.name == top.host_name || (!top.host_uri.is_empty() && f.host_uri == top.host_uri)
        })
        .map(|f| f.id);

    let mut body = div()
        .id("bayesian-radar-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(14.0))
        .gap(px(10.0))
        .overflow_y_scroll()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(section_eyebrow("NEXT PREDICTED SESSION", tokens))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .truncate()
                        .child(top.host_name.clone()),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child(top.reason.clone()),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(4.0))
                        .rounded_full()
                        .bg(tokens.tint(tokens.text_primary, 0.08))
                        .child(
                            div()
                                .h_full()
                                .w(relative(confidence as f32 / 100.0))
                                .rounded_full()
                                .bg(tokens.accent_sage),
                        ),
                ),
        );

    if let Some(ref tunnel) = top.predicted_tunnel {
        body = body.child(radar_meta_row("TUNNEL", tunnel, tokens));
    }
    if let Some(ref cwd) = top.predicted_cwd {
        body = body.child(radar_meta_row("CWD", cwd, tokens));
    }
    if let Some(ref snippet) = top.predicted_snippet {
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(section_eyebrow("FREQUENT SNIPPET", tokens))
                .child(
                    div()
                        .px(px(9.0))
                        .py(px(7.0))
                        .rounded(px(8.0))
                        .bg(tokens.bg_base)
                        .border_1()
                        .border_color(tokens.border_subtle)
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .text_color(tokens.text_secondary)
                        .child(snippet.clone()),
                ),
        );
    }

    body = body.child(
        primary_cta_button("radar-launch-btn", "Launch Predicted", tokens)
            .w_full()
            .on_click(cx.listener(move |this, _ev, window, cx| {
                if let Some(fid) = launch_fleet_id {
                    match this.core.connect_fleet_item(fid) {
                        Ok(_) => {
                            window.focus(&this.focus_handle, cx);
                            this.push_toast(format!("Bayesian Radar connected to {launch_host}"));
                        }
                        Err(err) => {
                            this.push_toast(format!("Connect failed ({launch_host}): {err}"));
                        }
                    }
                } else {
                    this.core.set_mode(WorkspaceMode::Fleet);
                    this.push_toast(format!(
                        "Host '{launch_host}' is not currently in saved Fleet"
                    ));
                }
                cx.notify();
            })),
    );

    if predictions.len() > 1 {
        let mut secondary = div().flex().flex_col().gap(px(6.0));
        for (idx, pred) in predictions.iter().skip(1).take(3).enumerate() {
            let pct = (pred.confidence * 100.0).clamp(0.0, 100.0).round() as u32;
            let host_label = pred.host_name.clone();
            let alt_fid = ws
                .core
                .fleet
                .iter()
                .find(|f| {
                    f.name == pred.host_name
                        || (!pred.host_uri.is_empty() && f.host_uri == pred.host_uri)
                })
                .map(|f| f.id);
            let hover_wash = tokens.hover_wash();

            secondary = secondary.child(
                div()
                    .id(("radar-alt", idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .bg(tokens.tint(tokens.bg_base, 0.45))
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_wash))
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        if let Some(fid) = alt_fid {
                            if this.core.connect_fleet_item(fid).is_ok() {
                                window.focus(&this.focus_handle, cx);
                                this.push_toast(format!("Connected to {host_label}"));
                            }
                        } else {
                            this.core.set_mode(WorkspaceMode::Fleet);
                            this.push_toast(format!("Selected predicted target: {host_label}"));
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .min_w_0()
                            .child(status_dot(tokens.accent_sage, 4.5))
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(11.0))
                                    .text_color(tokens.text_secondary)
                                    .truncate()
                                    .child(pred.host_name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(10.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tokens.accent_sage)
                            .child(format!("{pct}%")),
                    ),
            );
        }

        body = body
            .child(
                div()
                    .pt(px(4.0))
                    .child(section_eyebrow("RUNNER-UP PREDICTIONS", tokens)),
            )
            .child(secondary);
    }

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .w(px(310.0))
        .flex_shrink_0()
        .min_h_0()
        .overflow_hidden()
        .child(header)
        .child(body)
        .into_any_element()
}

fn radar_meta_row(label: &'static str, value: &str, tokens: &PaletteTokens) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .px(px(9.0))
        .py(px(6.0))
        .rounded(px(8.0))
        .bg(tokens.tint(tokens.bg_base, 0.44))
        .border_1()
        .border_color(tokens.border_subtle)
        .child(section_eyebrow(label, tokens))
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(11.0))
                .text_color(tokens.text_primary)
                .truncate()
                .child(value.to_string()),
        )
        .into_any_element()
}
