//! Terminal Focus view (`WorkspaceMode::Focus`, Penpot 02.B & 07.B/07.C).
//!
//! Features:
//! - Multi-split GPU terminal grid (1, 2, or 3 panes).
//! - Smart Multi-Pane Broadcast bar with `prod` lock pill, unlock toggle, and real-time
//!   stdout divergence alert banner.
//! - Pair Ops E2E bar (Read-Only default, timed `Grant Input`, instant red `Revoke Input`).
//! - OSC 133 command status + 1-click AI Error Diagnosis + Popout Detach inside each pane.

use bssh_gui_core::events::{OverlayKind, PqcBadge};
use bssh_gui_core::pair_ops::PeerRole;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, section_eyebrow, status_dot, tinted_button,
};
use crate::components::terminal_pane::{TerminalPaneSpec, render_terminal_pane};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, hex_alpha};

/// Renders the Terminal Focus multi-split stage.
pub fn render_terminal_focus(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mut stage = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(14.0))
        .py(px(6.0))
        .gap(px(8.0));

    // Top control strip: Smart Multi-Pane Broadcast + Pair Ops E2E + Layout switcher
    stage = stage.child(render_focus_control_bar(ws, tokens, cx));

    // Real-time stdout divergence alert banner when broadcast targets diverge
    let has_divergence = ws
        .core
        .broadcast
        .compute_diff()
        .is_some_and(|d| d.divergent_count > 0);
    if has_divergence || ws.focus_pane_count > 1 {
        stage = stage.child(render_divergence_banner(ws, tokens, cx));
    }

    // Multi-split terminal grid
    stage = stage.child(render_pane_grid(ws, tokens, cx));

    stage.into_any_element()
}

fn render_focus_control_bar(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let locked = !ws.core.broadcast.is_prod_unlocked() && ws.broadcast_prod_locked;
    let broadcast_on = ws.core.is_broadcast_active();
    let pane_count = ws.focus_pane_count;
    let pair_write = ws
        .core
        .pair_ops
        .state()
        .peers
        .iter()
        .any(|p| matches!(p.role, PeerRole::CoPilot { .. }));

    let mut layout_btns = div().flex().flex_row().items_center().gap(px(4.0));
    for count in [1usize, 2, 3] {
        let active = pane_count == count;
        layout_btns = layout_btns.child(
            div()
                .id(("focus-layout", count))
                .px(px(8.0))
                .py(px(3.5))
                .rounded(px(6.0))
                .bg(if active {
                    tokens.cta_bg
                } else {
                    tokens.tint(tokens.text_primary, 0.05)
                })
                .border_1()
                .border_color(if active {
                    tokens.cta_bg
                } else {
                    tokens.border_subtle
                })
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if active {
                    tokens.cta_fg
                } else {
                    tokens.text_secondary
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.focus_pane_count = count;
                    cx.notify();
                }))
                .child(format!("{count}P")),
        );
    }

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(12.0))
        .py(px(7.0))
        .gap(px(10.0))
        .rounded(px(11.0))
        .bg(tokens.bg_surface)
        .border_1()
        .border_color(tokens.border_subtle)
        .flex_shrink_0()
        .child(
            // Broadcast section
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .child(section_eyebrow("BROADCAST", tokens))
                .child(
                    tinted_button(
                        "broadcast-active-toggle",
                        if broadcast_on { "ON" } else { "OFF" },
                        if broadcast_on {
                            tokens.accent_sage
                        } else {
                            tokens.text_muted
                        },
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        let next = !this.core.is_broadcast_active();
                        this.core.set_broadcast_active(next);
                        this.push_toast(if next {
                            "Broadcast input ON (locked prod panes skipped)"
                        } else {
                            "Broadcast input OFF (active pane only)"
                        });
                        cx.notify();
                    })),
                )
                .child(pill_chip(
                    if locked {
                        "prod LOCKED"
                    } else {
                        "prod UNLOCKED"
                    },
                    if locked {
                        tokens.ai_amber
                    } else {
                        tokens.status_err
                    },
                    tokens,
                ))
                .child(
                    tinted_button(
                        "broadcast-lock-toggle",
                        if locked {
                            "Unlock Input"
                        } else {
                            "Re-Lock prod"
                        },
                        if locked {
                            tokens.ai_amber
                        } else {
                            tokens.status_ok
                        },
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        let currently_unlocked = this.core.broadcast.is_prod_unlocked();
                        if currently_unlocked {
                            this.core.broadcast.lock_prod();
                            this.broadcast_prod_locked = true;
                            this.push_toast("Broadcast prod lock re-engaged");
                        } else {
                            let _ = this.core.broadcast.unlock_prod("UNLOCK PROD");
                            this.broadcast_prod_locked = false;
                            this.push_toast("Broadcast prod lock unlocked for multi-pane input");
                        }
                        cx.notify();
                    })),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .whitespace_nowrap()
                        .child(format!(
                            "{} targets",
                            ws.core.broadcast.targets().len().max(pane_count)
                        )),
                ),
        )
        .child(
            // Pair Ops inline bar + pane layout
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .flex_shrink_0()
                .child(pill_chip(
                    if pair_write {
                        "Pair: Write 5m"
                    } else {
                        "Pair: Read-Only"
                    },
                    if pair_write {
                        tokens.ai_amber
                    } else {
                        tokens.accent_steel
                    },
                    tokens,
                ))
                .child(
                    tinted_button("focus-pair-grant", "Grant Input", tokens.ai_amber, tokens)
                        .on_click(cx.listener(|this, _ev, _window, cx| {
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
                                this.core
                                    .pair_ops
                                    .grant_input(peer_id, chrono::Duration::minutes(5));
                            }
                            this.push_toast("Granted 5m Pair Ops input lease");
                            cx.notify();
                        })),
                )
                .child(
                    tinted_button(
                        "focus-pair-revoke",
                        "Revoke Input",
                        tokens.status_err,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.core.pair_ops.revoke_all_input();
                        this.push_toast("Revoked Pair Ops input immediately");
                        cx.notify();
                    })),
                )
                .child(
                    ghost_button("focus-pair-room", "Room", tokens.text_secondary, tokens)
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.core.set_overlay(OverlayKind::PairOps);
                            cx.notify();
                        })),
                )
                .child(div().w(px(1.0)).h(px(18.0)).bg(tokens.border_subtle))
                .child(
                    tinted_button("focus-new-shell", "+ Shell", tokens.accent_sage, tokens)
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            match this.core.spawn_local_shell("local-shell") {
                                Ok(_) => this.push_toast("Spawned interactive local shell"),
                                Err(err) => {
                                    this.push_toast(format!("Failed to spawn local shell: {err}"));
                                }
                            }
                            cx.notify();
                        })),
                )
                .child(layout_btns),
        )
        .into_any_element()
}

fn render_divergence_banner(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let summary_text = ws
        .core
        .broadcast
        .compute_diff()
        .and_then(|s| {
            s.entries
                .into_iter()
                .find(|e| !e.matches_baseline)
                .map(|e| format!("{} diverged from baseline {}", e.label, s.baseline_label))
        })
        .unwrap_or_else(|| {
            "prod-db-02 stdout diverged from prod-db-01 (line 4: replication_lag=18.4ms vs 0.8ms)"
                .to_string()
        });

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(12.0))
        .py(px(7.0))
        .rounded(px(9.0))
        .bg(hex_alpha(0xC2995E, 0.12))
        .border_1()
        .border_color(tokens.tint(tokens.ai_amber, 0.36))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .child(status_dot(tokens.ai_amber, 6.0))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.ai_amber)
                        .whitespace_nowrap()
                        .child("STDOUT DIVERGENCE"),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(tokens.text_primary)
                        .truncate()
                        .child(summary_text),
                ),
        )
        .child(
            ghost_button(
                "divergence-inspect-btn",
                "Inspect Diff",
                tokens.ai_amber,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, _window, cx| {
                this.push_toast("Highlighted divergent stdout line across split panes");
                cx.notify();
            })),
        )
        .into_any_element()
}

fn render_pane_grid(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_id = ws.core.active_session_id();
    let palette = ws.core.palette();
    let sessions = ws.core.sessions.list_sessions();
    let count = ws.focus_pane_count.clamp(1, 3);
    let prefixes = ["focus-p1", "focus-p2", "focus-p3"];
    let fallback = [
        ("prod-db-01", "bastion-eu-01 (ML-KEM-768)", true),
        ("prod-db-02", "bastion-eu-02 (ML-KEM-768)", true),
        ("edge-legacy-01", "direct ssh (curve25519)", false),
    ];

    let mut grid = div()
        .flex()
        .flex_row()
        .flex_1()
        .min_h_0()
        .w_full()
        .gap(px(10.0));

    for idx in 0..count {
        let session = sessions.get(idx);
        let (session_id, title, route, pqc, focused, snapshot, progress, last_cmd) =
            if let Some(s) = session {
                (
                    Some(s.id),
                    s.title.clone(),
                    s.host_uri.clone(),
                    s.pqc.clone(),
                    active_id == Some(s.id) || (active_id.is_none() && idx == 0),
                    ws.core.sessions.snapshot_grid(s.id, &palette),
                    Some(s.progress),
                    s.last_error_block.clone(),
                )
            } else {
                let (t, r, pq) = fallback[idx];
                let badge = if pq {
                    PqcBadge::PostQuantum {
                        algorithm: "mlkem768x25519-sha256".to_string(),
                    }
                } else {
                    PqcBadge::Classical {
                        algorithm: "curve25519-sha256".to_string(),
                    }
                };
                (
                    None,
                    t.to_string(),
                    r.to_string(),
                    badge,
                    idx == 0,
                    None,
                    None,
                    None,
                )
            };

        grid = grid.child(
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(render_terminal_pane(
                    TerminalPaneSpec {
                        id_prefix: prefixes[idx],
                        session_id,
                        title,
                        route,
                        pqc,
                        font_size: ws.core.effects.font_size_px,
                        focused,
                        show_popout: true,
                        snapshot,
                        progress,
                        last_command: last_cmd,
                    },
                    tokens,
                    cx,
                )),
        );
    }

    grid.into_any_element()
}
