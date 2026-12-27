//! Add / Edit SSH Connection modal with 8 fields, route mode pills, and auth toggles.

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::overlay_card;
use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, icon_button, key_cap, pill_chip, primary_cta_button, section_eyebrow,
};
use crate::components::motion::{ease_out_cubic, lerp};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

const ROUTE_MODES: [(&str, &str, &str); 5] = [
    ("Direct", "server.example.com", "Hostname or IP"),
    ("Bastion", "10.0.1.42", "Private host via jump"),
    ("AWS SSM", "i-0abc123def456", "EC2 instance ID (ssm://)"),
    ("GCP IAP", "vm-prod-01", "Compute Engine instance"),
    ("Azure Bastion", "vm-eastus-01", "Azure VM resource name"),
];

/// Renders the Add or Edit SSH Connection modal depending on `ws.editing_host_id`.
pub fn render_add_host_modal(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let is_editing = ws.editing_host_id.is_some();
    let header_title = if is_editing {
        "Edit SSH Connection"
    } else {
        "New SSH Connection"
    };
    let header_icon = if is_editing { "edit" } else { "server" };
    let cta_label = if is_editing {
        "Update Connection"
    } else {
        "Save Connection"
    };
    let active_field = ws.add_host_active_field.min(7);
    let route_mode = ws.add_host_route_mode.min(ROUTE_MODES.len() - 1);
    let (_route_label, _route_placeholder, host_hint) = ROUTE_MODES[route_mode];
    let show_bastion_row = route_mode == 0
        || route_mode == 1
        || ws.add_host_is_synced
        || !ws.add_host_fields[5].value.trim().is_empty();
    let show_kerberos = ws.core.settings.modules.kerberos;
    let is_synced = ws.add_host_is_synced;
    let edit_id_opt = ws.editing_host_id;
    let hover_wash = tokens.hover_wash();

    let mut route_pills = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(5.0));
    for (idx, (label, placeholder, _hint)) in ROUTE_MODES.into_iter().enumerate() {
        let active = idx == route_mode;
        route_pills = route_pills.child(
            div()
                .id(("add-host-route", idx))
                .px(px(8.5))
                .py(px(4.0))
                .rounded(px(6.0))
                .bg(if active {
                    tokens.tint(tokens.accent_sage, 0.16)
                } else {
                    tokens.tint(tokens.text_primary, 0.04)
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
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    this.add_host_route_mode = idx;
                    this.add_host_fields[1].placeholder = placeholder.to_string();
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(label),
        );
    }

    let mut form = div()
        .id("host-modal-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .max_h(px(560.0))
        .p(px(16.0))
        .gap(px(10.0))
        .overflow_y_scroll();

    if is_synced {
        let has_overrides = !ws.add_host_local_overrides.is_empty();
        let mut override_pills = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(5.0));
        for field in &ws.add_host_local_overrides {
            override_pills =
                override_pills.child(pill_chip(field.clone(), tokens.ai_amber, tokens));
        }

        form = form.child(
            div()
                .flex()
                .flex_col()
                .gap(px(7.0))
                .px(px(11.0))
                .py(px(9.0))
                .rounded(px(8.0))
                .bg(tokens.tint(tokens.accent_steel, 0.08))
                .border_1()
                .border_color(tokens.tint(tokens.accent_steel, 0.28))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .flex_1()
                                .min_w_0()
                                .child(icon("refresh", 12.5, tokens.accent_steel))
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(tokens.text_primary)
                                        .min_w_0()
                                        .child("Synced host — edited fields are preserved on future syncs."),
                                ),
                        )
                        .when(has_overrides, |el| {
                            el.when_some(edit_id_opt, |el, edit_id| {
                                el.child(
                                    ghost_button(
                                        "add-host-reset-overrides",
                                        "Reset to synced",
                                        tokens.ai_amber,
                                        tokens,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _ev, window, cx| {
                                            match this.core.reset_connection_overrides(edit_id) {
                                                Ok(()) => {
                                                    this.close_add_host_modal();
                                                    this.push_toast(
                                                        "Reset local overrides — re-syncing from source",
                                                    );
                                                }
                                                Err(err) => {
                                                    this.push_toast(format!(
                                                        "Reset overrides failed: {err}"
                                                    ));
                                                }
                                            }
                                            window.focus(&this.focus_handle, cx);
                                            cx.notify();
                                        },
                                    )),
                                )
                            })
                        }),
                )
                .when(has_overrides, |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.0))
                            .child(section_eyebrow("OVERRIDES", tokens))
                            .child(override_pills),
                    )
                }),
        );
    }

    let hypervisor_toggle = ws.add_host_hypervisor_node.as_deref().map(|node| {
        let enabled = ws.add_host_jump_via_hypervisor;
        let label = format!("Jump via hypervisor node ({node})");
        div().flex().flex_row().items_center().child(
            div()
                .id("add-host-jump-hypervisor")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .px(px(9.0))
                .py(px(4.5))
                .rounded(px(6.0))
                .bg(if enabled {
                    tokens.tint(tokens.accent_sage, 0.16)
                } else {
                    tokens.tint(tokens.text_primary, 0.04)
                })
                .border_1()
                .border_color(if enabled {
                    tokens.tint(tokens.accent_sage, 0.44)
                } else {
                    tokens.border_subtle
                })
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .font_weight(if enabled {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if enabled {
                    tokens.accent_sage
                } else {
                    tokens.text_secondary
                })
                .max_w_full()
                .cursor_pointer()
                .when(!enabled, |el| el.hover(move |s| s.bg(hover_wash)))
                .on_click(cx.listener(|this, _ev, window, cx| {
                    this.add_host_jump_via_hypervisor = !this.add_host_jump_via_hypervisor;
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(icon(
                    if enabled { "check" } else { "network" },
                    11.5,
                    if enabled {
                        tokens.accent_sage
                    } else {
                        tokens.text_muted
                    },
                ))
                .child(div().min_w_0().truncate().child(label)),
        )
    });

    form = form.child(
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(section_eyebrow("ROUTE MODE", tokens))
            .child(route_pills)
            .when_some(hypervisor_toggle, |el, toggle| el.child(toggle)),
    );

    form = form.child(render_form_field_block(
        0,
        "NAME",
        Some("server"),
        "Display alias",
        active_field == 0,
        ws,
        tokens,
        cx,
    ));
    form = form.child(render_form_field_block(
        1,
        "HOST / INSTANCE / URI",
        Some("globe"),
        host_hint,
        active_field == 1,
        ws,
        tokens,
        cx,
    ));
    form = form.child(
        div()
            .flex()
            .flex_row()
            .w_full()
            .gap(px(10.0))
            .child(div().flex_1().min_w_0().child(render_form_field_block(
                2,
                "USER",
                Some("users"),
                "SSH username",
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
                        "PORT",
                        None,
                        "Default 22",
                        active_field == 3,
                        ws,
                        tokens,
                        cx,
                    )),
            ),
    );
    form = form.child(render_form_field_block(
        4,
        "IDENTITY KEY",
        Some("key"),
        "e.g. ~/.ssh/id_ed25519",
        active_field == 4,
        ws,
        tokens,
        cx,
    ));

    if show_bastion_row {
        let bastion_hint = if ws.add_host_jump_via_hypervisor {
            "Uses hypervisor node unless overridden"
        } else if route_mode == 1 {
            "Required for Bastion"
        } else {
            "Optional"
        };
        form = form.child(
            div()
                .flex()
                .flex_row()
                .w_full()
                .gap(px(10.0))
                .child(div().flex_1().min_w_0().child(render_form_field_block(
                    5,
                    "BASTION / JUMP HOST",
                    Some("network"),
                    bastion_hint,
                    active_field == 5,
                    ws,
                    tokens,
                    cx,
                )))
                .child(
                    div()
                        .w(px(148.0))
                        .flex_shrink_0()
                        .child(render_form_field_block(
                            6,
                            "BASTION USER",
                            Some("users"),
                            "Optional",
                            active_field == 6,
                            ws,
                            tokens,
                            cx,
                        )),
                ),
        );
    }

    form = form.child(render_form_field_block(
        7,
        "TAGS",
        Some("sliders"),
        "Comma-separated",
        active_field == 7,
        ws,
        tokens,
        cx,
    ));

    let mut toggles = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .pt(px(2.0))
        .child(
            render_auth_toggle(
                "add-host-toggle-agent",
                "Forward Agent (-A)",
                ws.add_host_forward_agent,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.add_host_forward_agent = !this.add_host_forward_agent;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        );

    if show_kerberos {
        toggles = toggles.child(
            render_auth_toggle(
                "add-host-toggle-krb",
                "Use Kerberos (-K)",
                ws.add_host_use_kerberos,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.add_host_use_kerberos = !this.add_host_use_kerberos;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        );
    }

    form = form.child(
        div()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .child(section_eyebrow("SECURITY & AUTH", tokens))
            .child(toggles),
    );

    let card =
        overlay_card(tokens, 500.0)
            .id("add-host-modal-card")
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
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(icon(header_icon, 14.0, tokens.accent_sage))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(tokens.text_primary)
                                    .child(header_title),
                            ),
                    )
                    .child(
                        icon_button("add-host-close-btn", "x", tokens.text_secondary, tokens)
                            .on_click(cx.listener(|this, _ev, window, cx| {
                                this.close_add_host_modal();
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            })),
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
                                    .child(if is_editing { "update" } else { "save" }),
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
                                        this.close_add_host_modal();
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                primary_cta_button("add-host-save-btn", cta_label, tokens)
                                    .on_click(cx.listener(|this, _ev, window, cx| {
                                        this.submit_add_host_form();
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
            this.close_add_host_modal();
            window.focus(&this.focus_handle, cx);
            cx.notify();
        }))
        .child(card)
        .into_any_element()
}

fn render_auth_toggle(
    id: &'static str,
    label: &'static str,
    enabled: bool,
    tokens: &PaletteTokens,
) -> gpui::Stateful<gpui::Div> {
    let hover_wash = tokens.hover_wash();
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(9.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .bg(if enabled {
            tokens.tint(tokens.status_ok, 0.14)
        } else {
            tokens.tint(tokens.text_primary, 0.04)
        })
        .border_1()
        .border_color(if enabled {
            tokens.tint(tokens.status_ok, 0.42)
        } else {
            tokens.border_subtle
        })
        .text_size(px(11.0))
        .font_weight(if enabled {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(if enabled {
            tokens.status_ok
        } else {
            tokens.text_secondary
        })
        .cursor_pointer()
        .when(!enabled, |el| el.hover(move |s| s.bg(hover_wash)))
        .child(icon(
            if enabled { "check" } else { "lock" },
            11.5,
            if enabled {
                tokens.status_ok
            } else {
                tokens.text_muted
            },
        ))
        .child(label)
}

#[expect(
    clippy::too_many_arguments,
    reason = "form field descriptor parameters keep the 8-field modal DRY"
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
