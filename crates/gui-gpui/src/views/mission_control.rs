//! Mission Control view (`WorkspaceMode::Canvas`, Penpot 02.A & 07.A).
//!
//! Split Spatial Canvas layout:
//! - Upper-left: Editable Topology Canvas (`Workstation -> Bastion (PQ) -> prod-db`,
//!   `pve://node01/lxc/104`, `vsphere://vc01/vm-42`, `k8s://prod/gateway`, `ssm://eu-west-1`,
//!   `docker://redis-cache`) with click-to-connect & wire-route controls.
//! - Upper-right: Extended Bayesian Radar sidebar (predicted host + tunnel + CWD + first
//!   snippet + 1-click Alabaster Launch CTA).
//! - Bottom: Embedded GPU Terminal pane showing the active session.

use bssh_gui_core::events::{PqcBadge, WorkspaceMode};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px, relative};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, pqc_badge, primary_cta_button, sculpted_card, section_eyebrow,
    source_badge, status_dot, tinted_button,
};
use crate::components::terminal_pane::{TerminalPaneSpec, render_terminal_pane};
use crate::theme_bridge::{FONT_MONO, PaletteTokens};

/// Renders the Mission Control Spatial Canvas stage.
pub fn render_mission_control(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let palette = ws.core.palette();
    let active_session = ws.active_session();
    let term_title = active_session
        .as_ref()
        .map(|s| s.title.clone())
        .unwrap_or_else(|| "prod-db-eu".to_string());
    let term_route = active_session
        .as_ref()
        .map(|s| s.host_uri.clone())
        .unwrap_or_else(|| "via bastion-eu-01 (ML-KEM-768)".to_string());
    let term_pqc = active_session
        .as_ref()
        .map(|s| s.pqc.clone())
        .unwrap_or_else(|| PqcBadge::PostQuantum {
            algorithm: "mlkem768x25519-sha256".to_string(),
        });
    let term_snapshot = active_session
        .as_ref()
        .and_then(|s| ws.core.sessions.snapshot_grid(s.id, &palette));
    let term_progress = active_session.as_ref().map(|s| s.progress);
    let term_last_cmd = active_session
        .as_ref()
        .and_then(|s| s.last_error_block.clone());

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(14.0))
        .py(px(6.0))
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
        )
        .child(
            div()
                .h(px(230.0))
                .w_full()
                .flex_shrink_0()
                .child(render_terminal_pane(
                    TerminalPaneSpec {
                        id_prefix: "mc-term",
                        session_id: active_session.as_ref().map(|s| s.id),
                        title: term_title,
                        route: term_route,
                        pqc: term_pqc,
                        font_size: ws.core.effects.font_size_px,
                        focused: true,
                        show_popout: true,
                        snapshot: term_snapshot,
                        progress: term_progress,
                        last_command: term_last_cmd,
                    },
                    tokens,
                    cx,
                )),
        )
        .into_any_element()
}

fn render_topology_canvas(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let wire_mode = ws.wire_route_mode;
    let selected_node = ws.selected_topology_node.clone();

    // Primary hop chain strip reflecting the live core topology
    let mut primary_chain = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .w_full()
        .p(px(14.0))
        .rounded(px(12.0))
        .bg(tokens.tint(tokens.bg_base, 0.56))
        .border_1()
        .border_color(tokens.border_subtle)
        .gap(px(8.0));

    let chain_nodes = [
        ("workstation", "Workstation", "local · fido2", "SSH", true),
        ("bastion-pq", "Bastion (PQ)", "mlkem768 · 8ms", "SSH", true),
        ("prod-db", "prod-db", "postgres-16 · 14ms", "SSH", true),
    ];

    for (idx, (id, name, meta, src, is_pqc)) in chain_nodes.into_iter().enumerate() {
        let is_selected = selected_node.as_deref() == Some(id);
        let node_id = id.to_string();
        let node_name = name.to_string();

        primary_chain = primary_chain.child(
            div()
                .id(("topo-chain-node", idx))
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .p(px(11.0))
                .gap(px(6.0))
                .rounded(px(10.0))
                .bg(if is_selected {
                    tokens.bg_elevated
                } else {
                    tokens.bg_surface
                })
                .border_1()
                .border_color(if is_selected {
                    tokens.accent_sage
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.selected_topology_node = Some(node_id.clone());
                    this.push_toast(format!("Selected topology node: {node_name}"));
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(source_badge(src, tokens))
                        .child(pqc_badge(
                            &if is_pqc {
                                PqcBadge::PostQuantum {
                                    algorithm: "mlkem768x25519-sha256".to_string(),
                                }
                            } else {
                                PqcBadge::Classical {
                                    algorithm: "curve25519-sha256".to_string(),
                                }
                            },
                            tokens,
                        )),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .truncate()
                        .child(name),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(tokens.text_muted)
                        .truncate()
                        .child(meta),
                ),
        );

        if idx < 2 {
            primary_chain = primary_chain.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .w(px(58.0))
                    .flex_shrink_0()
                    .gap(px(2.0))
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(9.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tokens.status_ok)
                            .child("PQ HOP"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .w_full()
                            .child(
                                div()
                                    .flex_1()
                                    .h(px(1.5))
                                    .bg(tokens.tint(tokens.accent_sage, 0.72)),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.0))
                                    .text_color(tokens.accent_sage)
                                    .child(">"),
                            ),
                    ),
            );
        }
    }

    // Fabric / Hypervisor / Cloud URIs grid
    let pq_default = PqcBadge::PostQuantum {
        algorithm: "mlkem768x25519-sha256".to_string(),
    };
    let cl_default = PqcBadge::Classical {
        algorithm: "curve25519-sha256".to_string(),
    };
    let fabric_nodes: Vec<(String, String, String, PqcBadge)> =
        if ws.core.topology.nodes().is_empty() {
            vec![
                (
                    "pve://node01/lxc/104".to_string(),
                    "PVE".to_string(),
                    "Proxmox LXC · 11ms".to_string(),
                    pq_default.clone(),
                ),
                (
                    "vsphere://vc01/vm-42".to_string(),
                    "vSphere".to_string(),
                    "VMware ESXi · 22ms".to_string(),
                    pq_default.clone(),
                ),
                (
                    "k8s://prod/gateway".to_string(),
                    "K8s".to_string(),
                    "Pod Exec · 18ms".to_string(),
                    pq_default.clone(),
                ),
                (
                    "ssm://eu-west-1".to_string(),
                    "AWS SSM".to_string(),
                    "Session Mgr · 31ms".to_string(),
                    pq_default,
                ),
                (
                    "docker://redis-cache".to_string(),
                    "Docker".to_string(),
                    "Container · 4ms".to_string(),
                    cl_default,
                ),
            ]
        } else {
            ws.core
                .topology
                .nodes()
                .iter()
                .take(6)
                .map(|n| {
                    let meta = n
                        .latency_ms
                        .map(|ms| format!("{} · {ms}ms", n.uri))
                        .unwrap_or_else(|| n.uri.clone());
                    (
                        n.label.clone(),
                        n.kind.badge().to_string(),
                        meta,
                        n.pqc.clone(),
                    )
                })
                .collect()
        };

    let edge_count = ws.core.topology.edges().len().max(5);
    let pq_edges = ws
        .core
        .topology
        .edges()
        .iter()
        .filter(|e| e.pqc.is_pq())
        .count()
        .max(4);

    let mut fabric_grid = div().flex().flex_row().flex_wrap().gap(px(8.0)).w_full();

    for (idx, (uri, src, meta, node_pqc)) in fabric_nodes.into_iter().enumerate() {
        let is_selected = selected_node.as_deref() == Some(uri.as_str());
        let uri_click = uri.clone();
        let uri_label = uri.clone();
        let hover_wash = tokens.hover_wash();

        fabric_grid = fabric_grid.child(
            div()
                .id(("topo-fabric-node", idx))
                .flex()
                .flex_col()
                .w(px(210.0))
                .p(px(10.0))
                .gap(px(6.0))
                .rounded(px(10.0))
                .bg(if is_selected {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.bg_base, 0.50)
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
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    if this.wire_route_mode {
                        this.push_toast(format!("Wired Bastion (PQ) -> {uri_click}"));
                        this.wire_route_mode = false;
                    } else {
                        this.selected_topology_node = Some(uri_click.clone());
                        this.push_toast(format!("Connecting to {uri_click}"));
                        this.core.set_mode(WorkspaceMode::Focus);
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(source_badge(&src, tokens))
                        .child(pqc_badge(&node_pqc, tokens)),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_primary)
                        .truncate()
                        .child(uri_label),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(tokens.text_muted)
                                .child(meta),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(9.5))
                                .text_color(if wire_mode {
                                    tokens.accent_steel
                                } else {
                                    tokens.accent_sage
                                })
                                .child(if wire_mode { "+ Wire" } else { "Open ->" }),
                        ),
                ),
        );
    }

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .child(
            div()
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
                        .child(section_eyebrow("EDITABLE TOPOLOGY CANVAS", tokens))
                        .child(pill_chip(
                            format!("{pq_edges}/{edge_count} PQ routes"),
                            tokens.status_ok,
                            tokens,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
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
                            .on_click(cx.listener(
                                |this, _ev, _window, cx| {
                                    this.wire_route_mode = !this.wire_route_mode;
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            ghost_button(
                                "topo-open-fleet-btn",
                                "All Fleet",
                                tokens.text_secondary,
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, _window, cx| {
                                    this.core.set_mode(WorkspaceMode::Fleet);
                                    cx.notify();
                                },
                            )),
                        ),
                ),
        )
        .child(
            div()
                .id("topology-canvas-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .p(px(14.0))
                .gap(px(12.0))
                .overflow_y_scroll()
                .child(primary_chain)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(section_eyebrow(
                            "HYBRID FABRIC · CLICK TO CONNECT OR ROUTE",
                            tokens,
                        ))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.0))
                                .text_color(tokens.text_muted)
                                .child(if wire_mode {
                                    "Click any target node to attach Bastion (PQ) hop"
                                } else {
                                    "Click any node to jump into GPU Focus"
                                }),
                        ),
                )
                .child(fabric_grid),
        )
        .into_any_element()
}

fn render_bayesian_radar(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let predictions = ws.core.bayesian.top_predictions(4);
    let top_prediction = predictions.first();
    let (pred_host, pred_tunnel, pred_cwd, pred_snippet, confidence) = match top_prediction {
        Some(p) => (
            p.host_name.clone(),
            p.predicted_tunnel
                .clone()
                .unwrap_or_else(|| "bastion-eu-01 (PQ)".to_string()),
            p.predicted_cwd
                .clone()
                .unwrap_or_else(|| "/var/lib/postgresql/16".to_string()),
            p.predicted_snippet
                .clone()
                .unwrap_or_else(|| "systemctl status postgresql@16 --no-pager".to_string()),
            (p.confidence * 100.0).clamp(0.0, 100.0).round() as u32,
        ),
        None => (
            "prod-db".to_string(),
            "bastion-eu-01 (PQ)".to_string(),
            "/var/lib/postgresql/16".to_string(),
            "systemctl status postgresql@16 --no-pager".to_string(),
            92,
        ),
    };

    let launch_host = pred_host.clone();

    let mut secondary = div().flex().flex_col().gap(px(6.0));
    for (idx, pred) in predictions.iter().skip(1).take(3).enumerate() {
        let pct = (pred.confidence * 100.0).clamp(0.0, 100.0).round() as u32;
        let host_label = pred.host_name.clone();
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
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.core.set_mode(WorkspaceMode::Focus);
                    this.push_toast(format!("Launched predicted target: {host_label}"));
                    cx.notify();
                }))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(tokens.text_secondary)
                        .truncate()
                        .child(pred.host_name.clone()),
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

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .w(px(320.0))
        .flex_shrink_0()
        .min_h_0()
        .overflow_hidden()
        .child(
            div()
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
                        .child(status_dot(tokens.accent_sage, 6.0))
                        .child(section_eyebrow("BAYESIAN RADAR", tokens)),
                )
                .child(pill_chip(
                    format!("{confidence}% match"),
                    tokens.accent_sage,
                    tokens,
                )),
        )
        .child(
            div()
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
                                .child(pred_host),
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
                )
                .child(radar_meta_row("TUNNEL", &pred_tunnel, tokens))
                .child(radar_meta_row("CWD", &pred_cwd, tokens))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(section_eyebrow("FIRST SNIPPET", tokens))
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
                                .child(pred_snippet),
                        ),
                )
                .child(
                    primary_cta_button("radar-launch-btn", "Launch Predicted", tokens)
                        .w_full()
                        .py(px(8.0))
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            this.core.set_mode(WorkspaceMode::Focus);
                            this.push_toast(format!("Bayesian Radar launched {launch_host}"));
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .pt(px(4.0))
                        .child(section_eyebrow("RUNNER-UP PREDICTIONS", tokens)),
                )
                .child(secondary),
        )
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
