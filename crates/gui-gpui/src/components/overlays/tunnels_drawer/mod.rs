//! Live Tunnels drawer showing runtime status, start/stop/delete actions,
//! and a collapsible `+ New Tunnel` form.

mod form;

use bssh_gui_core::app_core::TunnelEntry;
use bssh_gui_core::events::OverlayKind;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use self::form::render_new_tunnel_form;
use super::{PendingConfirmAction, overlay_card};
use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, icon_button, pill_chip, section_eyebrow, status_dot, tinted_button,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_tunnels_drawer(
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

    if ws.tunnel_form_open {
        rows = rows.child(render_new_tunnel_form(ws, tokens, cx));
    }

    if ws.core.tunnels.is_empty() {
        rows = rows.child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .py(px(28.0))
                .px(px(20.0))
                .gap(px(8.0))
                .rounded(px(10.0))
                .bg(tokens.bg_surface)
                .border_1()
                .border_color(tokens.border_subtle)
                .child(icon("network", 20.0, tokens.text_muted))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_secondary)
                        .child("No saved SSH tunnels"),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(tokens.text_muted)
                        .text_center()
                        .child(
                            "Use + New Tunnel above to create a Local, Remote, or Dynamic forward.",
                        ),
                ),
        );
    } else {
        for (idx, tunnel) in ws.core.tunnels.iter().enumerate() {
            rows = rows.child(render_tunnel_row(idx, tunnel, ws, tokens, cx));
        }
    }

    let toggle_label = if ws.tunnel_form_open {
        "Hide Form"
    } else {
        "+ New Tunnel"
    };

    overlay_card(tokens, 580.0)
        .id("tunnels-drawer-card")
        .on_click(|_ev, _window, cx| {
            cx.stop_propagation();
        })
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
                        .child(icon("network", 14.0, tokens.accent_sage))
                        .child(section_eyebrow("TUNNEL PIPELINES", tokens))
                        .child(pill_chip(
                            format!("{} saved", ws.core.tunnels.len()),
                            tokens.accent_sage,
                            tokens,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            ghost_button(
                                "tunnels-new-toggle",
                                toggle_label,
                                tokens.accent_sage,
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, _window, cx| {
                                    this.tunnel_form_open = !this.tunnel_form_open;
                                    this.tunnel_active_field = this.tunnel_form_open.then_some(0);
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            icon_button("tunnels-close", "x", tokens.text_secondary, tokens)
                                .on_click(cx.listener(|this, _ev, _window, cx| {
                                    this.core.set_overlay(OverlayKind::None);
                                    cx.notify();
                                })),
                        ),
                ),
        )
        .child(rows)
        .into_any_element()
}

fn render_tunnel_row(
    idx: usize,
    tunnel: &TunnelEntry,
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let tunnel_id = tunnel.id;
    let tunnel_name = tunnel.name.clone();
    let live = ws.core.live_tunnels.status(tunnel_id);
    let active = live.active;
    let has_error = live.last_error.is_some();
    let accent = if has_error {
        tokens.status_err
    } else if active {
        tokens.status_ok
    } else {
        tokens.text_muted
    };
    let status_text = if live.active_conns > 0 {
        format!("{} · {} conn", live.status_label, live.active_conns)
    } else {
        live.status_label.clone()
    };
    let border_color = if has_error {
        tokens.tint(tokens.status_err, 0.36)
    } else if active {
        tokens.tint(tokens.status_ok, 0.30)
    } else {
        tokens.border_subtle
    };
    let toggle_color = if active {
        tokens.ai_amber
    } else {
        tokens.accent_sage
    };

    div()
        .flex()
        .flex_col()
        .p(px(12.0))
        .gap(px(6.0))
        .rounded(px(10.0))
        .bg(tokens.bg_surface)
        .border_1()
        .border_color(border_color)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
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
                                        .truncate()
                                        .child(tunnel.name.clone()),
                                )
                                .child(pill_chip(status_text, accent, tokens)),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.0))
                                .text_color(tokens.text_secondary)
                                .truncate()
                                .child(format!("{} · {}", tunnel.host, tunnel.spec)),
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
                            tinted_button(
                                ("tunnel-toggle", idx),
                                if active { "Stop" } else { "Start" },
                                toggle_color,
                                tokens,
                            )
                            .on_click(cx.listener(
                                move |this, _ev, _window, cx| {
                                    this.core.toggle_tunnel(tunnel_id);
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            icon_button(("tunnel-delete", idx), "trash", tokens.status_err, tokens)
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
                                    this.request_confirm(PendingConfirmAction::DeleteTunnel {
                                        id: tunnel_id,
                                        name: tunnel_name.clone(),
                                    });
                                    cx.notify();
                                })),
                        ),
                ),
        )
        .when_some(live.last_error, |el, err| {
            el.child(
                div()
                    .font_family(FONT_MONO)
                    .text_size(px(10.0))
                    .text_color(tokens.status_err)
                    .truncate()
                    .child(err),
            )
        })
        .into_any_element()
}
