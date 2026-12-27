//! Top 3-Island floating command bar (Penpot Pages 02–07).
//!
//! 1. Left `BrandIsland`: geometric Bayesian-Wave + SSH Chevron indicator + `bssh` wordmark
//!    + active environment pill.
//! 2. Center `SessionSpotlightIsland`: clickable `^K` Spotlight trigger + active session tabs
//!    with `PQ`/`CL` cryptographic badges.
//! 3. Right `TelemetryPqcIsland`: active theme swatch indicator, PQC % pill, Pair Ops status
//!    pill, Tunnels & Snippets drawer triggers, and Settings gear button.

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use bssh_gui_core::pair_ops::PeerRole;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{key_cap, pqc_badge, status_dot, tinted_button};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, shadow_island, theme_label};

/// Renders the sculpted 3-Island floating top bar with zero fixed sidebar.
pub fn render_top_bar(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .w_full()
        .px(px(14.0))
        .pt(px(12.0))
        .pb(px(6.0))
        .gap(px(12.0))
        .flex_shrink_0()
        .child(render_brand_island(ws, tokens, cx))
        .child(render_session_spotlight_island(ws, tokens, cx))
        .child(render_telemetry_pqc_island(ws, tokens, cx))
        .into_any_element()
}

fn island_shell(tokens: &PaletteTokens) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .h(px(40.0))
        .px(px(10.0))
        .gap(px(8.0))
        .rounded(px(12.0))
        .bg(tokens.bg_glass)
        .border_1()
        .border_color(tokens.border_subtle)
        .shadow(shadow_island())
}

/// Geometric Bayesian-Wave + SSH Chevron mark rendered purely with GPUI primitives.
fn bayesian_brand_mark(tokens: &PaletteTokens) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .w(px(24.0))
        .h(px(24.0))
        .rounded(px(7.0))
        .bg(tokens.tint(tokens.accent_sage, 0.14))
        .border_1()
        .border_color(tokens.tint(tokens.accent_sage, 0.36))
        .gap(px(2.0))
        .child(
            div()
                .w(px(2.5))
                .h(px(7.0))
                .rounded_full()
                .bg(tokens.tint(tokens.accent_sage, 0.65)),
        )
        .child(
            div()
                .w(px(2.5))
                .h(px(12.0))
                .rounded_full()
                .bg(tokens.accent_sage),
        )
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(10.0))
                .font_weight(FontWeight::BOLD)
                .text_color(tokens.text_primary)
                .child(">"),
        )
}

fn render_brand_island(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let env_label = ws.active_environment.clone();
    island_shell(tokens)
        .id("brand-island")
        .cursor_pointer()
        .on_click(cx.listener(|this, _ev, _window, cx| {
            this.core.set_mode(WorkspaceMode::Canvas);
            this.core.set_overlay(OverlayKind::None);
            cx.notify();
        }))
        .child(bayesian_brand_mark(tokens))
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tokens.text_primary)
                .whitespace_nowrap()
                .child("bssh"),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .px(px(7.0))
                .py(px(2.0))
                .rounded_full()
                .bg(tokens.tint(tokens.accent_steel, 0.12))
                .border_1()
                .border_color(tokens.tint(tokens.accent_steel, 0.28))
                .font_family(FONT_MONO)
                .text_size(px(10.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tokens.accent_steel)
                .whitespace_nowrap()
                .child(status_dot(tokens.accent_sage, 5.0))
                .child(env_label),
        )
        .into_any_element()
}

fn render_session_spotlight_island(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_id = ws.core.active_session_id();
    let spotlight_active = matches!(ws.core.overlay, OverlayKind::Spotlight);
    let spotlight_bg = if spotlight_active {
        tokens.tint(tokens.cta_bg, 0.14)
    } else {
        tokens.tint(tokens.text_primary, 0.05)
    };
    let spotlight_border = if spotlight_active {
        tokens.border_strong
    } else {
        tokens.border_subtle
    };
    let hover_wash = tokens.hover_wash();

    let mut row = island_shell(tokens)
        .flex_1()
        .max_w(px(640.0))
        .overflow_hidden()
        .child(
            div()
                .id("spotlight-trigger")
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(9.0))
                .py(px(4.0))
                .rounded(px(7.0))
                .bg(spotlight_bg)
                .border_1()
                .border_color(spotlight_border)
                .cursor_pointer()
                .flex_shrink_0()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.toggle_overlay(OverlayKind::Spotlight);
                    cx.notify();
                }))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(tokens.text_secondary)
                        .whitespace_nowrap()
                        .child("Spotlight"),
                )
                .child(key_cap("^K", tokens)),
        )
        .child(
            div()
                .w(px(1.0))
                .h(px(18.0))
                .bg(tokens.border_subtle)
                .flex_shrink_0(),
        );

    let mut tabs = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .flex_1()
        .min_w_0()
        .overflow_hidden();

    for session in ws.core.sessions.list_sessions().into_iter().take(4) {
        let session_id = session.id;
        let is_active = active_id == Some(session_id);
        let tab_bg = if is_active {
            tokens.bg_elevated
        } else {
            tokens.tint(tokens.text_primary, 0.0)
        };
        let tab_border = if is_active {
            tokens.border_strong
        } else {
            tokens.tint(tokens.text_primary, 0.0)
        };
        let tab_fg = if is_active {
            tokens.text_primary
        } else {
            tokens.text_secondary
        };
        let tab_hover = tokens.hover_wash();

        tabs = tabs.child(
            div()
                .id(("session-tab", session_id.as_u128() as usize))
                .flex()
                .items_center()
                .gap(px(6.0))
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(7.0))
                .bg(tab_bg)
                .border_1()
                .border_color(tab_border)
                .cursor_pointer()
                .flex_shrink_0()
                .hover(move |s| s.bg(tab_hover))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.core.set_active_session(session_id);
                    if matches!(
                        this.core.mode,
                        WorkspaceMode::Fleet | WorkspaceMode::Settings
                    ) {
                        this.core.set_mode(WorkspaceMode::Focus);
                    }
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
                        .text_color(tab_fg)
                        .whitespace_nowrap()
                        .child(session.title.clone()),
                )
                .child(pqc_badge(&session.pqc, tokens)),
        );
    }

    row = row.child(tabs).child(
        tinted_button("topbar-new-shell", "+ Shell", tokens.accent_sage, tokens).on_click(
            cx.listener(|this, _ev, _window, cx| {
                match this.core.spawn_local_shell("local-shell") {
                    Ok(_) => {
                        this.core.set_overlay(OverlayKind::None);
                        this.push_toast("Spawned interactive local shell");
                    }
                    Err(err) => {
                        this.push_toast(format!("Failed to spawn local shell: {err}"));
                    }
                }
                cx.notify();
            }),
        ),
    );
    row.into_any_element()
}

fn render_telemetry_pqc_island(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let pqc_pct = ws.core.pqc_summary.readiness_percent;
    let pqc_color = if pqc_pct >= 90.0 {
        tokens.status_ok
    } else if pqc_pct >= 70.0 {
        tokens.ai_amber
    } else {
        tokens.status_err
    };

    let pair_state = ws.core.pair_ops.state();
    let pair_active = pair_state.active;
    let pair_write = pair_state
        .peers
        .iter()
        .any(|p| matches!(p.role, PeerRole::CoPilot { .. }));
    let pair_color = if pair_write {
        tokens.ai_amber
    } else if pair_active {
        tokens.accent_sage
    } else {
        tokens.text_muted
    };
    let pair_label = if pair_write {
        "Pair: Write"
    } else if pair_active {
        "Pair: E2E RO"
    } else {
        "Pair Ops"
    };

    let tunnels_open = matches!(ws.core.overlay, OverlayKind::Tunnels);
    let snippets_open = matches!(ws.core.overlay, OverlayKind::Snippets);
    let settings_active = matches!(ws.core.mode, WorkspaceMode::Settings);
    let active_tunnels = ws.core.tunnels.iter().filter(|t| t.active).count();
    let hover_wash = tokens.hover_wash();

    island_shell(tokens)
        .flex_shrink_0()
        .child(
            div()
                .id("theme-indicator-btn")
                .flex()
                .items_center()
                .gap(px(5.0))
                .px(px(7.0))
                .py(px(4.0))
                .rounded(px(7.0))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.core.set_mode(WorkspaceMode::Settings);
                    this.core.set_overlay(OverlayKind::None);
                    cx.notify();
                }))
                .child(status_dot(tokens.accent_sage, 7.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(tokens.text_secondary)
                        .whitespace_nowrap()
                        .child(theme_label(ws.core.theme)),
                ),
        )
        .child(
            div()
                .id("pqc-telemetry-pill")
                .flex()
                .items_center()
                .gap(px(5.0))
                .px(px(8.0))
                .py(px(3.5))
                .rounded_full()
                .bg(tokens.tint(pqc_color, 0.13))
                .border_1()
                .border_color(tokens.tint(pqc_color, 0.34))
                .cursor_pointer()
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.core.set_mode(WorkspaceMode::Trust);
                    this.core.set_overlay(OverlayKind::None);
                    cx.notify();
                }))
                .child(status_dot(pqc_color, 5.0))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pqc_color)
                        .whitespace_nowrap()
                        .child(format!("{pqc_pct:.0}% PQ")),
                ),
        )
        .child(
            div()
                .id("pair-ops-pill")
                .flex()
                .items_center()
                .gap(px(5.0))
                .px(px(8.0))
                .py(px(3.5))
                .rounded_full()
                .bg(tokens.tint(pair_color, 0.12))
                .border_1()
                .border_color(tokens.tint(pair_color, 0.30))
                .cursor_pointer()
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.toggle_overlay(OverlayKind::PairOps);
                    cx.notify();
                }))
                .child(status_dot(pair_color, 5.0))
                .child(
                    div()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pair_color)
                        .whitespace_nowrap()
                        .child(pair_label),
                ),
        )
        .child(
            div()
                .id("tunnels-drawer-btn")
                .flex()
                .items_center()
                .gap(px(4.0))
                .px(px(7.0))
                .py(px(4.0))
                .rounded(px(7.0))
                .bg(if tunnels_open {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.text_primary, 0.0)
                })
                .border_1()
                .border_color(if tunnels_open {
                    tokens.border_strong
                } else {
                    tokens.tint(tokens.text_primary, 0.0)
                })
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.toggle_overlay(OverlayKind::Tunnels);
                    cx.notify();
                }))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if tunnels_open {
                            tokens.text_primary
                        } else {
                            tokens.text_secondary
                        })
                        .whitespace_nowrap()
                        .child(format!("Tunnels ({active_tunnels})")),
                ),
        )
        .child(
            div()
                .id("snippets-drawer-btn")
                .flex()
                .items_center()
                .px(px(7.0))
                .py(px(4.0))
                .rounded(px(7.0))
                .bg(if snippets_open {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.text_primary, 0.0)
                })
                .border_1()
                .border_color(if snippets_open {
                    tokens.border_strong
                } else {
                    tokens.tint(tokens.text_primary, 0.0)
                })
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.toggle_overlay(OverlayKind::Snippets);
                    cx.notify();
                }))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if snippets_open {
                            tokens.text_primary
                        } else {
                            tokens.text_secondary
                        })
                        .whitespace_nowrap()
                        .child("Snippets"),
                ),
        )
        .child(
            div()
                .id("settings-gear-btn")
                .flex()
                .items_center()
                .justify_center()
                .w(px(28.0))
                .h(px(28.0))
                .rounded(px(7.0))
                .bg(if settings_active {
                    tokens.cta_bg
                } else {
                    tokens.tint(tokens.text_primary, 0.04)
                })
                .border_1()
                .border_color(if settings_active {
                    tokens.cta_bg
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.core.set_mode(WorkspaceMode::Settings);
                    this.core.set_overlay(OverlayKind::None);
                    cx.notify();
                }))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if settings_active {
                            tokens.cta_fg
                        } else {
                            tokens.text_secondary
                        })
                        .child("*"),
                ),
        )
        .into_any_element()
}
