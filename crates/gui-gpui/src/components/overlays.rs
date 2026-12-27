//! Floating Spatial Canvas overlays: Spotlight (`^K`), Tunnels drawer, Snippets drawer,
//! and Pair Ops E2E room modal.

use bssh_gui_core::events::{OverlayKind, PqcBadge, WorkspaceMode};
use bssh_gui_core::pair_ops::PeerRole;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, key_cap, pill_chip, pqc_badge, primary_cta_button, risk_badge, section_eyebrow,
    source_badge, status_dot, tinted_button,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, shadow_island};

/// Renders whichever floating overlay is currently active, or an empty wrapper.
pub fn render_active_overlay(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> Option<AnyElement> {
    let dialog = match ws.core.overlay {
        OverlayKind::None => return None,
        OverlayKind::Spotlight => render_spotlight_modal(ws, tokens, cx),
        OverlayKind::Tunnels => render_tunnels_drawer(ws, tokens, cx),
        OverlayKind::Snippets => render_snippets_drawer(ws, tokens, cx),
        OverlayKind::PairOps => render_pair_ops_modal(ws, tokens, cx),
    };

    Some(
        div()
            .id("overlay-scrim")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(tokens.scrim())
            .on_click(cx.listener(|this, _ev, _window, cx| {
                this.core.set_overlay(OverlayKind::None);
                cx.notify();
            }))
            .child(dialog)
            .into_any_element(),
    )
}

fn overlay_card(tokens: &PaletteTokens, width_px: f32) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .w(px(width_px))
        .max_h(px(540.0))
        .rounded(px(16.0))
        .bg(tokens.bg_elevated)
        .border_1()
        .border_color(tokens.border_strong)
        .shadow(shadow_island())
        .overflow_hidden()
}

fn render_spotlight_modal(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let items = ws
        .core
        .spotlight_filter(&ws.spotlight_query, ws.spotlight_pq_only);
    let pq_only = ws.spotlight_pq_only;
    let query_display = if ws.spotlight_query.is_empty() {
        "Search hosts, URIs, commands, or jump to a workspace mode...".to_string()
    } else {
        ws.spotlight_query.clone()
    };
    let hover_wash = tokens.hover_wash();

    let mut list = div()
        .id("spotlight-list-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(10.0))
        .gap(px(4.0))
        .overflow_y_scroll();

    list = list.child(
        div()
            .px(px(6.0))
            .pb(px(4.0))
            .child(section_eyebrow("FLEET TARGETS", tokens)),
    );

    if items.is_empty() {
        list = list.child(
            div()
                .p(px(16.0))
                .text_size(px(12.0))
                .text_color(tokens.text_muted)
                .child("No matching hosts for the active filter."),
        );
    } else {
        for (idx, item) in items.iter().enumerate() {
            let host_name = item.name.clone();
            let host_id = item.id;
            let latency_label = item
                .latency_ms
                .map(|ms| format!("{ms} ms"))
                .unwrap_or_else(|| "--".to_string());
            list = list.child(
                div()
                    .id(("spotlight-item", idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(9.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_wash))
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        this.core.set_overlay(OverlayKind::None);
                        match this.core.connect_fleet_item(host_id) {
                            Ok(_) => {
                                window.focus(&this.focus_handle, cx);
                                this.push_toast(format!("Connected to {host_name}"));
                            }
                            Err(err) => {
                                this.push_toast(format!("Connect failed ({host_name}): {err}"));
                            }
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .min_w_0()
                            .child(source_badge(&item.source_kind, tokens))
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(tokens.text_primary)
                                    .whitespace_nowrap()
                                    .child(item.name.clone()),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(11.0))
                                    .text_color(tokens.text_muted)
                                    .truncate()
                                    .child(item.host_uri.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.5))
                                    .text_color(tokens.text_muted)
                                    .child(latency_label),
                            )
                            .child(pqc_badge(&item.pqc, tokens)),
                    ),
            );
        }
    }

    // Quick workspace mode jumps
    list = list.child(
        div()
            .px(px(6.0))
            .pt(px(10.0))
            .pb(px(4.0))
            .child(section_eyebrow("JUMP TO WORKSPACE", tokens)),
    );
    let jumps = [
        ("Mission Control", WorkspaceMode::Canvas, "^1"),
        ("Terminal Focus", WorkspaceMode::Focus, "F"),
        ("Fleet Inventory", WorkspaceMode::Fleet, "^2"),
        ("Dual-Pane SFTP", WorkspaceMode::Files, "^3"),
        ("AI Jail Gate", WorkspaceMode::AiJail, "^4"),
        ("Trust & PQC", WorkspaceMode::Trust, "^5"),
        ("Signed Replay", WorkspaceMode::Replay, "^6"),
    ];
    for (idx, (label, mode, shortcut)) in jumps.into_iter().enumerate() {
        list = list.child(
            div()
                .id(("spotlight-jump", idx))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(8.0))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.core.set_mode(mode);
                    this.core.set_overlay(OverlayKind::None);
                    cx.notify();
                }))
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(tokens.text_secondary)
                        .child(label),
                )
                .child(key_cap(shortcut, tokens)),
        );
    }

    overlay_card(tokens, 640.0)
        .id("spotlight-modal-card")
        .on_click(|_ev, _window, _cx| {
            // Swallow click so backdrop scrim does not close the modal.
        })
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(14.0))
                .py(px(12.0))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .gap(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .font_family(FONT_MONO)
                        .text_size(px(12.5))
                        .text_color(if ws.spotlight_query.is_empty() {
                            tokens.text_muted
                        } else {
                            tokens.text_primary
                        })
                        .child(query_display),
                )
                .child(
                    div()
                        .id("spotlight-pq-filter")
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .px(px(8.0))
                        .py(px(3.5))
                        .rounded_full()
                        .bg(if pq_only {
                            tokens.tint(tokens.status_ok, 0.20)
                        } else {
                            tokens.tint(tokens.text_primary, 0.06)
                        })
                        .border_1()
                        .border_color(if pq_only {
                            tokens.tint(tokens.status_ok, 0.50)
                        } else {
                            tokens.border_subtle
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.spotlight_pq_only = !this.spotlight_pq_only;
                            cx.notify();
                        }))
                        .child(status_dot(
                            if pq_only {
                                tokens.status_ok
                            } else {
                                tokens.text_muted
                            },
                            5.0,
                        ))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if pq_only {
                                    tokens.status_ok
                                } else {
                                    tokens.text_secondary
                                })
                                .child("PQ Only"),
                        ),
                )
                .child(key_cap("Esc", tokens)),
        )
        .child(list)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(14.0))
                .py(px(8.0))
                .border_t_1()
                .border_color(tokens.border_subtle)
                .bg(tokens.bg_surface)
                .text_size(px(10.5))
                .text_color(tokens.text_muted)
                .child("Fuzzy search across SSH, Proxmox, vSphere, K8s, Docker, AWS SSM")
                .child("Click host to open GPU Terminal"),
        )
        .into_any_element()
}

fn render_tunnels_drawer(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mut rows = div()
        .id("tunnels-drawer-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(12.0))
        .gap(px(8.0))
        .overflow_y_scroll();

    for (idx, tunnel) in ws.core.tunnels.iter().enumerate() {
        let tunnel_id = tunnel.id;
        let active = tunnel.active;
        let accent = if active {
            tokens.status_ok
        } else {
            tokens.text_muted
        };

        rows = rows.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .p(px(12.0))
                .rounded(px(10.0))
                .bg(tokens.bg_surface)
                .border_1()
                .border_color(if active {
                    tokens.tint(tokens.status_ok, 0.30)
                } else {
                    tokens.border_subtle
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(7.0))
                                .child(status_dot(accent, 6.0))
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_primary)
                                        .child(tunnel.name.clone()),
                                ),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.0))
                                .text_color(tokens.text_secondary)
                                .child(format!("{} · {}", tunnel.host, tunnel.spec)),
                        ),
                )
                .child(
                    tinted_button(
                        ("tunnel-toggle", idx),
                        if active { "Active" } else { "Stopped" },
                        accent,
                        tokens,
                    )
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.core.toggle_tunnel(tunnel_id);
                        cx.notify();
                    })),
                ),
        );
    }

    overlay_card(tokens, 560.0)
        .id("tunnels-drawer-card")
        .on_click(|_ev, _window, _cx| {})
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(16.0))
                .py(px(12.0))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(section_eyebrow("LIVE TUNNEL PIPELINES", tokens))
                        .child(pill_chip(
                            format!("{} total", ws.core.tunnels.len()),
                            tokens.accent_sage,
                            tokens,
                        )),
                )
                .child(
                    ghost_button("tunnels-close", "Close", tokens.text_secondary, tokens).on_click(
                        cx.listener(|this, _ev, _window, cx| {
                            this.core.set_overlay(OverlayKind::None);
                            cx.notify();
                        }),
                    ),
                ),
        )
        .child(rows)
        .into_any_element()
}

fn render_snippets_drawer(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mut rows = div()
        .id("snippets-drawer-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(12.0))
        .gap(px(8.0))
        .overflow_y_scroll();

    for (idx, snippet) in ws.core.snippets.iter().enumerate() {
        let title = snippet.name.clone();
        rows = rows.child(
            div()
                .flex()
                .flex_col()
                .p(px(12.0))
                .gap(px(8.0))
                .rounded(px(10.0))
                .bg(tokens.bg_surface)
                .border_1()
                .border_color(tokens.border_subtle)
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
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_primary)
                                        .child(snippet.name.clone()),
                                )
                                .child(risk_badge(&snippet.risk, tokens)),
                        )
                        .child(
                            primary_cta_button(("snippet-send", idx), "Send to Terminal", tokens)
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
                                    this.core.set_overlay(OverlayKind::None);
                                    this.core.set_mode(WorkspaceMode::Focus);
                                    this.push_toast(format!("Injected snippet \"{title}\""));
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(7.0))
                        .bg(tokens.bg_base)
                        .border_1()
                        .border_color(tokens.border_subtle)
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(tokens.text_secondary)
                        .child(snippet.command.clone()),
                ),
        );
    }

    overlay_card(tokens, 600.0)
        .id("snippets-drawer-card")
        .on_click(|_ev, _window, _cx| {})
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(16.0))
                .py(px(12.0))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .child(section_eyebrow("SEARCHABLE SNIPPETS & RUNBOOKS", tokens))
                .child(
                    ghost_button("snippets-close", "Close", tokens.text_secondary, tokens)
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.core.set_overlay(OverlayKind::None);
                            cx.notify();
                        })),
                ),
        )
        .child(rows)
        .into_any_element()
}

fn render_pair_ops_modal(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let pair = ws.core.pair_ops.state();
    let room_id = pair
        .room_id
        .clone()
        .unwrap_or_else(|| "pair-eu-94a2".to_string());
    let input_granted = pair
        .peers
        .iter()
        .any(|p| matches!(p.role, PeerRole::CoPilot { .. }));
    let pq_badge = PqcBadge::PostQuantum {
        algorithm: "mlkem768x25519-sha256".to_string(),
    };

    let mut peers_col = div().flex().flex_col().gap(px(6.0));
    for peer in &pair.peers {
        let (role_label, role_color) = match peer.role {
            PeerRole::ReadOnly => ("READ-ONLY", tokens.accent_steel),
            PeerRole::CoPilot { .. } => ("WRITE (TIMED)", tokens.ai_amber),
        };
        peers_col = peers_col.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(9.0))
                .bg(tokens.bg_surface)
                .border_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(status_dot(role_color, 6.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tokens.text_primary)
                                .child(peer.display_name.clone()),
                        ),
                )
                .child(pill_chip(role_label, role_color, tokens)),
        );
    }

    overlay_card(tokens, 520.0)
        .id("pair-ops-modal-card")
        .on_click(|_ev, _window, _cx| {})
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(16.0))
                .py(px(12.0))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(section_eyebrow(
                            "PAIR OPS · ZERO-KNOWLEDGE E2E ROOM",
                            tokens,
                        ))
                        .child(pqc_badge(&pq_badge, tokens)),
                )
                .child(
                    ghost_button("pair-close", "Close", tokens.text_secondary, tokens).on_click(
                        cx.listener(|this, _ev, _window, cx| {
                            this.core.set_overlay(OverlayKind::None);
                            cx.notify();
                        }),
                    ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .p(px(16.0))
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .p(px(12.0))
                        .rounded(px(10.0))
                        .bg(tokens.bg_surface)
                        .border_1()
                        .border_color(tokens.border_subtle)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(section_eyebrow("ROOM IDENTIFIER", tokens))
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_primary)
                                        .child(room_id),
                                ),
                        )
                        .child(if pair.active {
                            pill_chip("ML-KEM-768 + AES-256-GCM", tokens.status_ok, tokens)
                                .into_any_element()
                        } else {
                            tinted_button(
                                "pair-start-room",
                                "Start Room",
                                tokens.accent_sage,
                                tokens,
                            )
                            .on_click(cx.listener(|this, _ev, _window, cx| {
                                let room = this.core.pair_ops.start_room();
                                this.push_toast(format!("Pair Ops: opened room {room}"));
                                cx.notify();
                            }))
                            .into_any_element()
                        }),
                )
                .child(section_eyebrow("CONNECTED PEERS", tokens))
                .child(peers_col)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .pt(px(4.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(tokens.text_muted)
                                .child(if input_granted {
                                    "Timed write lease active · expires in 05:00"
                                } else {
                                    "Default Read-Only safety lock enabled"
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    tinted_button(
                                        "pair-grant-5m",
                                        "Grant 5m Input",
                                        tokens.ai_amber,
                                        tokens,
                                    )
                                    .on_click(cx.listener(
                                        |this, _ev, _window, cx| {
                                            if !this.core.pair_ops.state().active {
                                                let _ = this.core.pair_ops.start_room();
                                            }
                                            let peer_ids: Vec<_> = this
                                                .core
                                                .pair_ops
                                                .state()
                                                .peers
                                                .iter()
                                                .map(|p| p.device_id)
                                                .collect();
                                            for peer_id in peer_ids {
                                                this.core.pair_ops.grant_input(
                                                    peer_id,
                                                    chrono::Duration::minutes(5),
                                                );
                                            }
                                            this.push_toast(
                                                "Pair Ops: granted 5m timed input lease",
                                            );
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    tinted_button(
                                        "pair-revoke",
                                        "Revoke Input",
                                        tokens.status_err,
                                        tokens,
                                    )
                                    .on_click(cx.listener(
                                        |this, _ev, _window, cx| {
                                            this.core.pair_ops.revoke_all_input();
                                            this.push_toast(
                                                "Pair Ops: revoked remote input immediately",
                                            );
                                            cx.notify();
                                        },
                                    )),
                                ),
                        ),
                ),
        )
        .into_any_element()
}
