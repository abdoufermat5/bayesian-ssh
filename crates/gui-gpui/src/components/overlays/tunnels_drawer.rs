//! Live Tunnels drawer showing runtime status, start/stop/delete actions,
//! and a collapsible `+ New Tunnel` form.

use bayesian_ssh::models::TunnelKind;
use bssh_gui_core::app_core::TunnelEntry;
use bssh_gui_core::events::OverlayKind;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::overlay_card;
use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, icon_button, pill_chip, primary_cta_button, section_eyebrow, status_dot,
    tinted_button,
};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

const TUNNEL_KINDS: [(TunnelKind, &str); 3] = [
    (TunnelKind::Local, "Local -L"),
    (TunnelKind::Remote, "Remote -R"),
    (TunnelKind::Dynamic, "Dynamic -D"),
];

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

    overlay_card(tokens, 580.0)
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
                                if ws.tunnel_form_open {
                                    "Hide Form"
                                } else {
                                    "+ New Tunnel"
                                },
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

    div()
        .flex()
        .flex_col()
        .p(px(12.0))
        .gap(px(6.0))
        .rounded(px(10.0))
        .bg(tokens.bg_surface)
        .border_1()
        .border_color(if has_error {
            tokens.tint(tokens.status_err, 0.36)
        } else if active {
            tokens.tint(tokens.status_ok, 0.30)
        } else {
            tokens.border_subtle
        })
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
                                if active {
                                    tokens.ai_amber
                                } else {
                                    tokens.accent_sage
                                },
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
                                    match this.core.delete_tunnel(tunnel_id) {
                                        Ok(()) => {
                                            this.push_toast(format!(
                                                "Deleted tunnel '{tunnel_name}'"
                                            ));
                                        }
                                        Err(err) => {
                                            this.push_toast(format!("Delete tunnel failed: {err}"));
                                        }
                                    }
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

fn render_new_tunnel_form(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let kind_idx = ws.tunnel_kind_index.min(TUNNEL_KINDS.len() - 1);
    let (selected_kind, _) = TUNNEL_KINDS[kind_idx];
    let is_dynamic = matches!(selected_kind, TunnelKind::Dynamic);
    let fleet_len = ws.core.fleet.len();
    let host_label = ws
        .core
        .fleet
        .get(if fleet_len == 0 {
            0
        } else {
            ws.tunnel_host_index % fleet_len
        })
        .map(|h| format!("{} ({})", h.name, h.host_uri))
        .unwrap_or_else(|| "No saved hosts available".to_string());
    let hover_wash = tokens.hover_wash();

    let mut kind_chips = div().flex().flex_row().items_center().gap(px(6.0));
    for (idx, (_kind, label)) in TUNNEL_KINDS.into_iter().enumerate() {
        let active = idx == kind_idx;
        kind_chips = kind_chips.child(
            div()
                .id(("tunnel-kind-chip", idx))
                .px(px(9.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .bg(if active {
                    tokens.tint(tokens.accent_sage, 0.16)
                } else {
                    tokens.tint(tokens.bg_base, 0.60)
                })
                .border_1()
                .border_color(if active {
                    tokens.tint(tokens.accent_sage, 0.44)
                } else {
                    tokens.border_subtle
                })
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if active {
                    tokens.accent_sage
                } else {
                    tokens.text_secondary
                })
                .cursor_pointer()
                .when(!active, |el| el.hover(move |s| s.bg(hover_wash)))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.tunnel_kind_index = idx;
                    cx.notify();
                }))
                .child(label),
        );
    }

    let mut form = div()
        .flex()
        .flex_col()
        .p(px(12.0))
        .gap(px(9.0))
        .rounded(px(10.0))
        .bg(tokens.tint(tokens.bg_base, 0.62))
        .border_1()
        .border_color(tokens.tint(tokens.accent_sage, 0.30))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(section_eyebrow("NEW TUNNEL PROFILE", tokens))
                .child(kind_chips),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .min_w_0()
                        .child(icon("server", 12.5, tokens.text_muted))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.0))
                                .text_color(tokens.text_primary)
                                .truncate()
                                .child(host_label),
                        ),
                )
                .child(
                    ghost_button(
                        "tunnel-cycle-host",
                        "Switch Host",
                        tokens.text_secondary,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        if !this.core.fleet.is_empty() {
                            this.tunnel_host_index =
                                (this.tunnel_host_index + 1) % this.core.fleet.len();
                        }
                        cx.notify();
                    })),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(8.0))
                .child(div().flex_1().min_w_0().child(tunnel_field(
                    0,
                    Some("network"),
                    ws,
                    tokens,
                    cx,
                )))
                .child(
                    div()
                        .w(px(120.0))
                        .flex_shrink_0()
                        .child(tunnel_field(1, None, ws, tokens, cx)),
                ),
        );

    if !is_dynamic {
        form = form.child(
            div()
                .flex()
                .flex_row()
                .gap(px(8.0))
                .child(div().flex_1().min_w_0().child(tunnel_field(
                    2,
                    Some("globe"),
                    ws,
                    tokens,
                    cx,
                )))
                .child(
                    div()
                        .w(px(120.0))
                        .flex_shrink_0()
                        .child(tunnel_field(3, None, ws, tokens, cx)),
                ),
        );
    }

    form.child(div().flex().flex_row().justify_end().child(
        primary_cta_button("tunnel-create-btn", "Create Tunnel", tokens).on_click(cx.listener(
            move |this, _ev, _window, cx| {
                submit_new_tunnel(this, selected_kind);
                cx.notify();
            },
        )),
    ))
    .into_any_element()
}

fn tunnel_field(
    idx: usize,
    icon_name: Option<&'static str>,
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    render_text_field(
        ("tunnel-field", idx),
        &ws.tunnel_fields[idx],
        ws.tunnel_active_field == Some(idx),
        icon_name,
        tokens,
    )
    .on_click(cx.listener(move |this, _ev, window, cx| {
        this.tunnel_active_field = Some(idx);
        window.focus(&this.focus_handle, cx);
        cx.notify();
    }))
    .into_any_element()
}

fn submit_new_tunnel(ws: &mut BsshWorkspace, kind: TunnelKind) {
    let Some(host) = ws
        .core
        .fleet
        .get(ws.tunnel_host_index % ws.core.fleet.len().max(1))
    else {
        ws.push_toast("Add an SSH host before creating a tunnel");
        return;
    };
    let conn_id = host.id;
    let name = ws.tunnel_fields[0].value.trim().to_string();
    if name.is_empty() {
        ws.push_toast("Tunnel name cannot be empty");
        ws.tunnel_active_field = Some(0);
        return;
    }
    let Ok(bind_port) = ws.tunnel_fields[1].value.trim().parse::<u16>() else {
        ws.push_toast("Enter a valid bind port (1–65535)");
        ws.tunnel_active_field = Some(1);
        return;
    };
    let (remote_host, remote_port) = if matches!(kind, TunnelKind::Dynamic) {
        (None, None)
    } else {
        let rh = ws.tunnel_fields[2].value.trim().to_string();
        let rh_opt = Some(if rh.is_empty() {
            "127.0.0.1".to_string()
        } else {
            rh
        });
        let rp = ws.tunnel_fields[3].value.trim();
        let rp_opt = if rp.is_empty() {
            Some(bind_port)
        } else if let Ok(p) = rp.parse::<u16>() {
            Some(p)
        } else {
            ws.push_toast("Enter a valid remote port (1–65535)");
            ws.tunnel_active_field = Some(3);
            return;
        };
        (rh_opt, rp_opt)
    };

    match ws.core.create_tunnel(
        name.clone(),
        conn_id,
        kind,
        bind_port,
        remote_host,
        remote_port,
    ) {
        Ok(()) => {
            for field in &mut ws.tunnel_fields {
                field.clear();
            }
            ws.tunnel_form_open = false;
            ws.tunnel_active_field = None;
            ws.push_toast(format!("Created tunnel '{name}'"));
        }
        Err(err) => {
            ws.push_toast(format!("Create tunnel failed: {err}"));
        }
    }
}
