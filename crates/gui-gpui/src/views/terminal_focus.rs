//! Primary Terminal workspace (`WorkspaceMode::Focus`).
//!
//! Clean session tab bar + 1/2/3 split GPU terminal panes.
//! Broadcast guardrail and Pair Ops bars stay completely hidden until explicitly toggled on.

use bssh_gui_core::events::OverlayKind;
use bssh_gui_core::pair_ops::PeerRole;
use bssh_gui_core::terminal::TerminalSessionSummary;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, section_eyebrow, status_dot, tinted_button,
};
use crate::components::terminal_pane::{TerminalPaneSpec, render_terminal_pane};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, hex_alpha};

/// Renders the full-bleed Terminal workspace.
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
        .px(px(10.0))
        .py(px(8.0))
        .gap(px(8.0));

    // Clean 32px session tab & layout strip
    stage = stage.child(render_session_tab_bar(ws, tokens, cx));

    // Contextual Broadcast bar — ONLY shown when Broadcast is toggled ON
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

    // Main terminal pane(s)
    stage = stage.child(render_pane_grid(ws, tokens, cx));

    stage.into_any_element()
}

fn render_session_tab_bar(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_id = ws.core.active_session_id();
    let sessions = ws.core.sessions.list_sessions();
    let pane_count = ws.focus_pane_count;
    let broadcast_on = ws.core.is_broadcast_active();
    let pair_active = ws.core.pair_ops.state().active;
    let hover_wash = tokens.hover_wash();

    let mut tabs = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .flex_1()
        .min_w_0()
        .overflow_hidden();

    for session in sessions {
        let sid = session.id;
        let is_active = active_id == Some(sid);
        tabs = tabs.child(
            div()
                .id(("term-tab", sid.as_u128() as usize))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .h(px(28.0))
                .px(px(10.0))
                .rounded(px(6.0))
                .bg(if is_active {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.text_primary, 0.0)
                })
                .border_1()
                .border_color(if is_active {
                    tokens.border_strong
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .flex_shrink_0()
                .hover(move |s| if is_active { s } else { s.bg(hover_wash) })
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    this.core.set_active_session(sid);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(status_dot(
                    if is_active {
                        tokens.accent_sage
                    } else {
                        tokens.text_muted
                    },
                    5.0,
                ))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .font_weight(if is_active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if is_active {
                            tokens.text_primary
                        } else {
                            tokens.text_secondary
                        })
                        .whitespace_nowrap()
                        .child(session.title),
                ),
        );
    }

    tabs = tabs.child(
        div()
            .id("term-tab-add")
            .flex()
            .items_center()
            .justify_center()
            .w(px(26.0))
            .h(px(26.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(tokens.border_subtle)
            .cursor_pointer()
            .flex_shrink_0()
            .hover(move |s| s.bg(hover_wash))
            .on_click(cx.listener(|this, _ev, window, cx| {
                match this.core.spawn_local_shell("shell") {
                    Ok(_) => window.focus(&this.focus_handle, cx),
                    Err(err) => this.push_toast(format!("Failed to open shell: {err}")),
                }
                cx.notify();
            }))
            .child(
                div()
                    .font_family(FONT_MONO)
                    .text_size(px(13.0))
                    .text_color(tokens.text_secondary)
                    .child("+"),
            ),
    );

    let mut splits = div().flex().flex_row().items_center().gap(px(3.0));
    for count in [1usize, 2, 3] {
        let active = pane_count == count;
        splits = splits.child(
            div()
                .id(("focus-layout", count))
                .px(px(7.0))
                .py(px(3.0))
                .rounded(px(5.0))
                .bg(if active {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.text_primary, 0.0)
                })
                .border_1()
                .border_color(if active {
                    tokens.border_strong
                } else {
                    tokens.border_subtle
                })
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if active {
                    tokens.text_primary
                } else {
                    tokens.text_muted
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    this.focus_pane_count = count;
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(format!("{count}P")),
        );
    }

    let controls = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0()
        .child(
            ghost_button(
                "broadcast-active-toggle",
                if broadcast_on {
                    "Broadcast: ON"
                } else {
                    "Broadcast"
                },
                if broadcast_on {
                    tokens.ai_amber
                } else {
                    tokens.text_secondary
                },
                tokens,
            )
            .on_click(cx.listener(|this, _ev, window, cx| {
                let next = !this.core.is_broadcast_active();
                this.core.set_broadcast_active(next);
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        )
        .child(
            ghost_button(
                "focus-pair-room",
                if pair_active { "Pair: Live" } else { "Pair" },
                if pair_active {
                    tokens.accent_sage
                } else {
                    tokens.text_secondary
                },
                tokens,
            )
            .on_click(cx.listener(|this, _ev, _window, cx| {
                this.toggle_overlay(OverlayKind::PairOps);
                cx.notify();
            })),
        )
        .child(div().w(px(1.0)).h(px(16.0)).bg(tokens.border_subtle))
        .child(splits);

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .flex_shrink_0()
        .child(tabs)
        .child(controls)
        .into_any_element()
}

fn render_broadcast_strip(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let locked = !ws.core.broadcast.is_prod_unlocked() && ws.broadcast_prod_locked;

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(7.0))
        .bg(hex_alpha(0xC2995E, 0.10))
        .border_1()
        .border_color(tokens.tint(tokens.ai_amber, 0.35))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(status_dot(tokens.ai_amber, 6.0))
                .child(section_eyebrow("MULTI-PANE BROADCAST ACTIVE", tokens))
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
                )),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    tinted_button(
                        "broadcast-lock-toggle",
                        if locked {
                            "Unlock prod"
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
                    .on_click(cx.listener(|this, _ev, window, cx| {
                        this.broadcast_prod_locked = !this.broadcast_prod_locked;
                        if this.broadcast_prod_locked {
                            this.core.broadcast.lock_prod();
                        } else {
                            this.core.broadcast.unlock_prod("UNLOCK PROD");
                        }
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    })),
                )
                .child(
                    ghost_button(
                        "broadcast-stop",
                        "Stop Broadcast",
                        tokens.text_secondary,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, window, cx| {
                        this.core.set_broadcast_active(false);
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    })),
                ),
        )
        .into_any_element()
}

fn render_pair_ops_strip(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let pair_write = ws
        .core
        .pair_ops
        .state()
        .peers
        .iter()
        .any(|p| matches!(p.role, PeerRole::CoPilot { .. }));

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(7.0))
        .bg(tokens.bg_surface)
        .border_1()
        .border_color(tokens.tint(tokens.accent_sage, 0.35))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(status_dot(tokens.accent_sage, 6.0))
                .child(section_eyebrow("PAIR OPS E2E LIVE", tokens))
                .child(pill_chip(
                    if pair_write {
                        "Co-Pilot Write"
                    } else {
                        "Read-Only"
                    },
                    if pair_write {
                        tokens.ai_amber
                    } else {
                        tokens.accent_sage
                    },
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
                        "focus-pair-grant",
                        "Grant 5m Input",
                        tokens.accent_sage,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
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
                        cx.notify();
                    })),
                ),
        )
        .into_any_element()
}

fn render_divergence_banner(
    baseline: String,
    divergent_count: usize,
    tokens: &PaletteTokens,
    _cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(7.0))
        .bg(hex_alpha(0xC47070, 0.12))
        .border_1()
        .border_color(tokens.tint(tokens.status_err, 0.38))
        .flex_shrink_0()
        .child(status_dot(tokens.status_err, 6.0))
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(11.0))
                .text_color(tokens.text_primary)
                .child(format!(
                    "{divergent_count} pane(s) diverged from baseline {baseline}"
                )),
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
    let all_sessions = ws.core.sessions.list_sessions();
    let count = ws.focus_pane_count.clamp(1, 3);
    let prefixes = ["focus-p1", "focus-p2", "focus-p3"];

    // Always place the currently active session in pane 0 (or visible in the split)
    // so clicking a tab or spawning `+ Shell` immediately shows it!
    let mut visible: Vec<TerminalSessionSummary> = Vec::with_capacity(count);
    if let Some(aid) = active_id
        && let Some(active_session) = all_sessions.iter().find(|s| s.id == aid)
    {
        visible.push(active_session.clone());
    }
    for s in &all_sessions {
        if visible.len() >= count {
            break;
        }
        if !visible.iter().any(|v| v.id == s.id) {
            visible.push(s.clone());
        }
    }

    if visible.is_empty() {
        return div()
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .rounded(px(8.0))
            .bg(tokens.bg_base)
            .border_1()
            .border_color(tokens.border_subtle)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(tokens.text_secondary)
                            .child("No open terminal sessions"),
                    )
                    .child(
                        tinted_button(
                            "empty-open-shell",
                            "Open Local Shell",
                            tokens.accent_sage,
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            let _ = this.core.spawn_local_shell("shell");
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
            )
            .into_any_element();
    }

    let mut grid = div()
        .flex()
        .flex_row()
        .flex_1()
        .min_h_0()
        .w_full()
        .gap(px(8.0));

    for (idx, s) in visible.into_iter().enumerate() {
        let focused = active_id == Some(s.id) || (active_id.is_none() && idx == 0);
        let snapshot = ws.core.sessions.snapshot_grid(s.id, &palette);
        grid = grid.child(
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(render_terminal_pane(
                    TerminalPaneSpec {
                        id_prefix: prefixes[idx],
                        session_id: Some(s.id),
                        title: s.title,
                        route: s.host_uri,
                        pqc: s.pqc,
                        font_size: ws.core.effects.font_size_px,
                        focused,
                        show_popout: false,
                        snapshot,
                        progress: Some(s.progress),
                        last_command: s.last_error_block,
                    },
                    tokens,
                    cx,
                )),
        );
    }

    grid.into_any_element()
}
