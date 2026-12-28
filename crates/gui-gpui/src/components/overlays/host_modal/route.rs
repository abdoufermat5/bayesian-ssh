//! Synced-host override banner and route mode selector pills for the SSH connection modal.

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, pill_chip, section_eyebrow};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) const ROUTE_MODES: [(&str, &str, &str); 5] = [
    ("Direct", "server.example.com", "Hostname or IP"),
    ("Bastion", "10.0.1.42", "Private host via jump"),
    ("AWS SSM", "i-0abc123def456", "EC2 instance ID (ssm://)"),
    ("GCP IAP", "vm-prod-01", "Compute Engine instance"),
    ("Azure Bastion", "vm-eastus-01", "Azure VM resource name"),
];

pub(super) fn render_synced_banner(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let has_overrides = !ws.add_host_local_overrides.is_empty();
    let edit_id_opt = ws.editing_host_id;

    let mut override_pills = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(5.0));
    for field in &ws.add_host_local_overrides {
        override_pills = override_pills.child(pill_chip(field.clone(), tokens.ai_amber, tokens));
    }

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
                                .child(
                                    "Synced host — edited fields are preserved on future syncs.",
                                ),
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
        })
        .into_any_element()
}

pub(super) fn render_route_section(
    ws: &BsshWorkspace,
    route_mode: usize,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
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

    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(section_eyebrow("ROUTE MODE", tokens))
        .child(route_pills)
        .when_some(hypervisor_toggle, |el, toggle| el.child(toggle))
        .into_any_element()
}
