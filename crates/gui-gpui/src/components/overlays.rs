//! Floating workstation overlays: Command Palette (`^K`), Add Connection dialog,
//! Tunnels drawer, Snippets drawer, and Pair Ops E2E room modal.

use bssh_gui_core::events::{OverlayKind, PqcBadge, WorkspaceMode};
use bssh_gui_core::pair_ops::PeerRole;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, icon_button, key_cap, pill_chip, pqc_badge, primary_cta_button, risk_badge,
    section_eyebrow, source_badge, status_dot, tinted_button,
};
use crate::components::motion::{ease_out_cubic, lerp};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, shadow_island};

/// Renders whichever floating overlay is currently active, or `None`.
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

    let t = ease_out_cubic(ws.motion.overlay_reveal.value);
    let slide_y = lerp(12.0, 0.0, t);

    Some(
        div()
            .id("overlay-scrim")
            .occlude()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .pt(px(slide_y))
            .opacity(t)
            .bg(tokens.scrim())
            .on_click(cx.listener(|this, _ev, _window, cx| {
                this.core.set_overlay(OverlayKind::None);
                cx.notify();
            }))
            .child(dialog)
            .into_any_element(),
    )
}

/// Renders the Add SSH Connection modal with 6 interactive text inputs persisted to SQLite.
pub fn render_add_host_modal(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_field = ws.add_host_active_field.min(5);

    let field_defs: [(&'static str, Option<&'static str>, &'static str); 6] = [
        ("NAME", Some("server"), "Display alias"),
        ("HOST / IP", Some("globe"), "Required"),
        ("USER", Some("users"), "SSH username"),
        ("PORT", None, "Default 22"),
        ("BASTION / JUMP HOST", Some("network"), "Optional"),
        ("TAGS", Some("sliders"), "Comma-separated"),
    ];

    let mut form = div().flex().flex_col().p(px(16.0)).gap(px(10.0));

    // Row 0: Name
    form = form.child(render_form_field_block(
        0,
        field_defs[0].0,
        field_defs[0].1,
        field_defs[0].2,
        active_field == 0,
        ws,
        tokens,
        cx,
    ));

    // Row 1: Host / IP
    form = form.child(render_form_field_block(
        1,
        field_defs[1].0,
        field_defs[1].1,
        field_defs[1].2,
        active_field == 1,
        ws,
        tokens,
        cx,
    ));

    // Row 2: User + Port side by side
    form = form.child(
        div()
            .flex()
            .flex_row()
            .w_full()
            .gap(px(10.0))
            .child(div().flex_1().min_w_0().child(render_form_field_block(
                2,
                field_defs[2].0,
                field_defs[2].1,
                field_defs[2].2,
                active_field == 2,
                ws,
                tokens,
                cx,
            )))
            .child(
                div()
                    .w(px(116.0))
                    .flex_shrink_0()
                    .child(render_form_field_block(
                        3,
                        field_defs[3].0,
                        field_defs[3].1,
                        field_defs[3].2,
                        active_field == 3,
                        ws,
                        tokens,
                        cx,
                    )),
            ),
    );

    // Row 3: Bastion (optional)
    form = form.child(render_form_field_block(
        4,
        field_defs[4].0,
        field_defs[4].1,
        field_defs[4].2,
        active_field == 4,
        ws,
        tokens,
        cx,
    ));

    // Row 4: Tags (comma-separated)
    form = form.child(render_form_field_block(
        5,
        field_defs[5].0,
        field_defs[5].1,
        field_defs[5].2,
        active_field == 5,
        ws,
        tokens,
        cx,
    ));

    let card = overlay_card(tokens, 460.0)
        .id("add-host-modal-card")
        .on_click(|_ev, _window, _cx| {
            // Swallow click so backdrop scrim does not close the dialog.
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
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(icon("server", 14.0, tokens.accent_sage))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_primary)
                                .child("New SSH Connection"),
                        ),
                )
                .child(
                    icon_button("add-host-close-btn", "x", tokens.text_secondary, tokens).on_click(
                        cx.listener(|this, _ev, window, cx| {
                            this.add_host_open = false;
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        }),
                    ),
                ),
        )
        .child(form)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(16.0))
                .py(px(12.0))
                .border_t_1()
                .border_color(tokens.border_subtle)
                .bg(tokens.bg_surface)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(key_cap("Tab", tokens))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(tokens.text_muted)
                                .child("next"),
                        )
                        .child(key_cap("Enter", tokens))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(tokens.text_muted)
                                .child("save"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            ghost_button(
                                "add-host-cancel-btn",
                                "Cancel",
                                tokens.text_secondary,
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, window, cx| {
                                    this.add_host_open = false;
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            primary_cta_button("add-host-save-btn", "Save Connection", tokens)
                                .on_click(cx.listener(|this, _ev, window, cx| {
                                    this.submit_add_host();
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                })),
                        ),
                ),
        );

    let t = ease_out_cubic(ws.motion.overlay_reveal.value);
    let slide_y = lerp(12.0, 0.0, t);

    div()
        .id("add-host-scrim")
        .occlude()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .pt(px(slide_y))
        .opacity(t)
        .bg(tokens.scrim())
        .on_click(cx.listener(|this, _ev, window, cx| {
            this.add_host_open = false;
            window.focus(&this.focus_handle, cx);
            cx.notify();
        }))
        .child(card)
        .into_any_element()
}

#[expect(
    clippy::too_many_arguments,
    reason = "form field descriptor parameters keep the 6-field modal DRY"
)]
fn render_form_field_block(
    idx: usize,
    label: &'static str,
    icon_name: Option<&'static str>,
    hint: &'static str,
    focused: bool,
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(section_eyebrow(label, tokens))
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(tokens.text_muted)
                        .child(hint),
                ),
        )
        .child(
            render_text_field(
                ("add-host-field", idx),
                &ws.add_host_fields[idx],
                focused,
                icon_name,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, window, cx| {
                this.add_host_active_field = idx;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        )
        .into_any_element()
}

fn overlay_card(tokens: &PaletteTokens, width_px: f32) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .w(px(width_px))
        .max_h(px(560.0))
        .rounded(px(14.0))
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
        .spotlight_filter(&ws.spotlight_field.value, ws.spotlight_pq_only);
    let pq_only = ws.spotlight_pq_only;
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
            .child(section_eyebrow("SAVED HOSTS", tokens)),
    );

    if items.is_empty() {
        let mut empty = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .px(px(12.0))
            .py(px(14.0))
            .rounded(px(8.0))
            .bg(tokens.bg_surface)
            .border_1()
            .border_color(tokens.border_subtle)
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(tokens.text_muted)
                    .child(if ws.core.fleet.is_empty() {
                        "No saved SSH connections yet."
                    } else {
                        "No matching hosts for the current query."
                    }),
            );
        if ws.core.fleet.is_empty() {
            empty = empty.child(
                primary_cta_button("spotlight-add-first-host", "Add Host", tokens).on_click(
                    cx.listener(|this, _ev, window, cx| {
                        this.open_add_host_modal();
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    }),
                ),
            );
        }
        list = list.child(empty);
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
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_wash))
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        this.core.set_overlay(OverlayKind::None);
                        this.spotlight_field.clear();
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
                            .child(icon("server", 13.0, tokens.accent_sage))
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
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .flex_shrink_0()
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

    // Quick workspace mode jumps with SVG icons
    list = list.child(
        div()
            .px(px(6.0))
            .pt(px(10.0))
            .pb(px(4.0))
            .child(section_eyebrow("JUMP TO WORKSPACE", tokens)),
    );
    let jumps: [(&'static str, &'static str, WorkspaceMode, &'static str); 8] = [
        ("terminal", "Terminal Workspace", WorkspaceMode::Focus, "^1"),
        ("network", "Topology Canvas", WorkspaceMode::Canvas, "^2"),
        ("server", "Fleet Inventory", WorkspaceMode::Fleet, "^3"),
        ("folder", "Local & SFTP Files", WorkspaceMode::Files, "^4"),
        ("shield", "Trust & PQC Posture", WorkspaceMode::Trust, "^5"),
        ("sparkles", "AI Jail Gate", WorkspaceMode::AiJail, "^6"),
        ("play", "Signed Session Replay", WorkspaceMode::Replay, "^7"),
        (
            "settings",
            "Preferences & Themes",
            WorkspaceMode::Settings,
            "^,",
        ),
    ];
    for (idx, (icon_name, label, mode, shortcut)) in jumps.into_iter().enumerate() {
        list = list.child(
            div()
                .id(("spotlight-jump", idx))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(7.0))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    this.core.set_mode(mode);
                    this.core.set_overlay(OverlayKind::None);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(icon(icon_name, 13.0, tokens.text_muted))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(tokens.text_secondary)
                                .child(label),
                        ),
                )
                .child(key_cap(shortcut, tokens)),
        );
    }

    overlay_card(tokens, 620.0)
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
                .px(px(12.0))
                .py(px(10.0))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .gap(px(8.0))
                .child(div().flex_1().min_w_0().child(render_text_field(
                    "spotlight-search-input",
                    &ws.spotlight_field,
                    true,
                    Some("search"),
                    tokens,
                )))
                .child(
                    div()
                        .id("spotlight-pq-filter")
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(if pq_only {
                            tokens.tint(tokens.status_ok, 0.20)
                        } else {
                            tokens.tint(tokens.text_primary, 0.05)
                        })
                        .border_1()
                        .border_color(if pq_only {
                            tokens.tint(tokens.status_ok, 0.50)
                        } else {
                            tokens.border_subtle
                        })
                        .cursor_pointer()
                        .flex_shrink_0()
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.spotlight_pq_only = !this.spotlight_pq_only;
                            cx.notify();
                        }))
                        .child(icon(
                            "shield",
                            11.5,
                            if pq_only {
                                tokens.status_ok
                            } else {
                                tokens.text_muted
                            },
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
                .child("Press Enter to connect to top host")
                .child("Click any host to open GPU Terminal"),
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

    if ws.core.tunnels.is_empty() {
        rows = rows.child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .py(px(32.0))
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
                        .child("Create tunnels via `bssh tunnel add` or connect a host to forward ports."),
                ),
        );
    } else {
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
                        .on_click(cx.listener(
                            move |this, _ev, _window, cx| {
                                this.core.toggle_tunnel(tunnel_id);
                                cx.notify();
                            },
                        )),
                    ),
            );
        }
    }

    overlay_card(tokens, 540.0)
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
                    icon_button("tunnels-close", "x", tokens.text_secondary, tokens).on_click(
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

    if ws.core.snippets.is_empty() {
        rows = rows.child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .py(px(32.0))
                .px(px(20.0))
                .gap(px(8.0))
                .rounded(px(10.0))
                .bg(tokens.bg_surface)
                .border_1()
                .border_color(tokens.border_subtle)
                .child(icon("terminal", 20.0, tokens.text_muted))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_secondary)
                        .child("No saved snippets or runbooks"),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(tokens.text_muted)
                        .child("Add reusable commands with `bssh snippet add` to inject them into any terminal."),
                ),
        );
    } else {
        for (idx, snippet) in ws.core.snippets.iter().enumerate() {
            let title = snippet.name.clone();
            let command = snippet.command.clone();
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
                                primary_cta_button(
                                    ("snippet-send", idx),
                                    "Send to Terminal",
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    move |this, _ev, window, cx| {
                                        this.core.set_overlay(OverlayKind::None);
                                        this.core.set_mode(WorkspaceMode::Focus);
                                        let _ = this.core.send_input_active(command.as_bytes());
                                        window.focus(&this.focus_handle, cx);
                                        this.push_toast(format!("Injected snippet \"{title}\""));
                                        cx.notify();
                                    },
                                )),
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
    }

    overlay_card(tokens, 580.0)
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
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(icon("terminal", 14.0, tokens.accent_sage))
                        .child(section_eyebrow("SNIPPETS & RUNBOOKS", tokens)),
                )
                .child(
                    icon_button("snippets-close", "x", tokens.text_secondary, tokens).on_click(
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

fn render_pair_ops_modal(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let pair = ws.core.pair_ops.state();
    let room_id = pair
        .room_id
        .clone()
        .unwrap_or_else(|| "Not started".to_string());
    let input_granted = pair
        .peers
        .iter()
        .any(|p| matches!(p.role, PeerRole::CoPilot { .. }));
    let pq_badge = PqcBadge::PostQuantum {
        algorithm: "mlkem768x25519-sha256".to_string(),
    };

    let mut peers_col = div().flex().flex_col().gap(px(6.0));
    if pair.peers.is_empty() {
        peers_col = peers_col.child(
            div()
                .px(px(12.0))
                .py(px(10.0))
                .rounded(px(8.0))
                .bg(tokens.bg_surface)
                .border_1()
                .border_color(tokens.border_subtle)
                .text_size(px(11.5))
                .text_color(tokens.text_muted)
                .child("No peers connected yet. Start a room and share the room ID."),
        );
    } else {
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
                    .rounded(px(8.0))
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
                        .child(icon("users", 14.0, tokens.accent_sage))
                        .child(section_eyebrow("PAIR OPS · ZERO-KNOWLEDGE E2E", tokens))
                        .child(pqc_badge(&pq_badge, tokens)),
                )
                .child(
                    icon_button("pair-close", "x", tokens.text_secondary, tokens).on_click(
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
