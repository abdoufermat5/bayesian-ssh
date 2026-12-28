//! Fleet onboarding banner and bulk bastion assignment bar.

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, icon_button, pill_chip, primary_cta_button, sculpted_card, tinted_button,
};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{PaletteTokens, icon};

pub(super) fn render_onboarding_banner(
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    sculpted_card(tokens)
        .flex()
        .flex_col()
        .px(px(16.0))
        .py(px(13.0))
        .gap(px(10.0))
        .flex_shrink_0()
        .border_color(tokens.tint(tokens.accent_sage, 0.32))
        .bg(tokens.tint(tokens.accent_sage, 0.06))
        .child(
            div()
                .flex()
                .flex_row()
                .items_start()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(30.0))
                                .h(px(30.0))
                                .flex_shrink_0()
                                .rounded(px(8.0))
                                .bg(tokens.tint(tokens.accent_sage, 0.14))
                                .border_1()
                                .border_color(tokens.tint(tokens.accent_sage, 0.30))
                                .child(icon("server", 14.0, tokens.accent_sage)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_primary)
                                        .child("Discover your infrastructure in seconds"),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(tokens.text_secondary)
                                        .child(
                                            "Scan local SSH, Tailscale, Docker, Kubernetes, or connect Proxmox, VMware, and cloud accounts directly.",
                                        ),
                                ),
                        ),
                )
                .child(
                    icon_button("fleet-banner-dismiss", "x", tokens.text_muted, tokens).on_click(
                        cx.listener(|this, _ev, _window, cx| {
                            this.fleet_banner_dismissed = true;
                            cx.notify();
                        }),
                    ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(
                    primary_cta_button(
                        "fleet-onboard-discover",
                        "Auto-Discover Local Sources",
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.fleet_search_focused = false;
                        if !this.core.settings.modules.cloud_sources {
                            this.core.settings.modules.cloud_sources = true;
                            this.persist_settings();
                        }
                        this.fleet_sources_open = true;
                        this.source_discover_open = true;
                        let detected = this.core.discover_local_sources();
                        if detected.is_empty() {
                            this.push_toast("Discovery opened — no new local sources detected");
                        } else {
                            this.push_toast(format!(
                                "Discovered {} local infrastructure source(s)",
                                detected.len()
                            ));
                        }
                        cx.notify();
                    })),
                )
                .child(
                    ghost_button(
                        "fleet-onboard-add-source",
                        "Add Proxmox / VMware / Cloud",
                        tokens.text_secondary,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.fleet_search_focused = false;
                        if !this.core.settings.modules.cloud_sources {
                            this.core.settings.modules.cloud_sources = true;
                            this.persist_settings();
                        }
                        this.fleet_sources_open = true;
                        this.source_discover_open = false;
                        cx.notify();
                    })),
                ),
        )
        .into_any_element()
}

pub(super) fn render_bulk_bastion_bar(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let selected_count = ws.batch_selected_hosts.len();
    let selected_ids = ws.batch_selected_hosts.clone();
    let clear_ids = selected_ids.clone();
    let open = ws.bulk_bastion_open;
    let bastion_focused = open && ws.bulk_bastion_active == Some(0);
    let user_focused = open && ws.bulk_bastion_active == Some(1);

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .px(px(12.0))
        .py(px(9.0))
        .gap(px(8.0))
        .flex_shrink_0()
        .border_color(tokens.tint(tokens.accent_sage, 0.30))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(pill_chip(
                            format!("{selected_count} selected"),
                            tokens.accent_sage,
                            tokens,
                        ))
                        .child(
                            tinted_button(
                                "fleet-bulk-bastion-toggle",
                                "Set Bastion…",
                                tokens.accent_steel,
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, window, cx| {
                                    this.bulk_bastion_open = !this.bulk_bastion_open;
                                    if this.bulk_bastion_open {
                                        this.bulk_bastion_active = Some(0);
                                        this.fleet_search_focused = false;
                                        this.batch_cmd_focused = false;
                                        this.source_active_key = None;
                                        window.focus(&this.focus_handle, cx);
                                    } else {
                                        this.bulk_bastion_active = None;
                                    }
                                    cx.notify();
                                },
                            )),
                        ),
                )
                .child(
                    ghost_button(
                        "fleet-bulk-clear-selection",
                        "Clear Selection",
                        tokens.text_secondary,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.batch_selected_hosts.clear();
                        this.bulk_bastion_open = false;
                        this.bulk_bastion_active = None;
                        cx.notify();
                    })),
                ),
        )
        .when(open, |el| {
            el.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .pt(px(2.0))
                    .border_t_1()
                    .border_color(tokens.border_subtle)
                    .child(
                        div().flex_1().min_w(px(200.0)).child(
                            render_text_field(
                                "fleet-bulk-bastion-input",
                                &ws.bulk_bastion_field,
                                bastion_focused,
                                Some("network"),
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, window, cx| {
                                    this.bulk_bastion_active = Some(0);
                                    this.fleet_search_focused = false;
                                    this.batch_cmd_focused = false;
                                    this.source_active_key = None;
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                },
                            )),
                        ),
                    )
                    .child(
                        div().w(px(190.0)).flex_shrink_0().child(
                            render_text_field(
                                "fleet-bulk-bastion-user-input",
                                &ws.bulk_bastion_user_field,
                                user_focused,
                                Some("users"),
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, window, cx| {
                                    this.bulk_bastion_active = Some(1);
                                    this.fleet_search_focused = false;
                                    this.batch_cmd_focused = false;
                                    this.source_active_key = None;
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                },
                            )),
                        ),
                    )
                    .child(
                        primary_cta_button("fleet-bulk-bastion-apply", "Apply", tokens).on_click(
                            cx.listener(move |this, _ev, _window, cx| {
                                let raw_b = this.bulk_bastion_field.value.trim().to_string();
                                let raw_u = this.bulk_bastion_user_field.value.trim().to_string();
                                let bastion = (!raw_b.is_empty()).then_some(raw_b.as_str());
                                let user = (!raw_u.is_empty()).then_some(raw_u.as_str());
                                match this.core.bulk_set_bastion(&selected_ids, bastion, user) {
                                    Ok(count) => {
                                        this.bulk_bastion_open = false;
                                        this.bulk_bastion_active = None;
                                        this.bulk_bastion_field.clear();
                                        this.bulk_bastion_user_field.clear();
                                        let verb = if bastion.is_some() {
                                            "Updated bastion on"
                                        } else {
                                            "Cleared bastion on"
                                        };
                                        this.push_toast(format!("{verb} {count} host(s)"));
                                    }
                                    Err(err) => {
                                        this.push_toast(format!("Bulk bastion failed: {err}"));
                                    }
                                }
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        ghost_button(
                            "fleet-bulk-bastion-clear",
                            "Clear Bastion",
                            tokens.text_secondary,
                            tokens,
                        )
                        .on_click(cx.listener(
                            move |this, _ev, _window, cx| {
                                match this.core.bulk_set_bastion(&clear_ids, None, None) {
                                    Ok(count) => {
                                        this.bulk_bastion_open = false;
                                        this.bulk_bastion_active = None;
                                        this.bulk_bastion_field.clear();
                                        this.bulk_bastion_user_field.clear();
                                        this.push_toast(format!(
                                            "Cleared bastion on {count} host(s)"
                                        ));
                                    }
                                    Err(err) => {
                                        this.push_toast(format!("Clear bastion failed: {err}"));
                                    }
                                }
                                cx.notify();
                            },
                        )),
                    ),
            )
        })
        .into_any_element()
}
