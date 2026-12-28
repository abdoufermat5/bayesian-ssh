//! Local offline auto-discovery section for inventory sources.

use bssh_gui_core::events::ToastLevel;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::helpers::{
    cached_spec_for_kind, populate_form_from_detected, source_kind_accent, source_kind_short,
};
use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, primary_cta_button, section_eyebrow, tinted_button,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_discover_section(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let detected = &ws.core.detected_sources;

    let mut body = div().flex().flex_col().gap(px(6.0));
    if detected.is_empty() {
        body = body.child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(7.0))
                .bg(tokens.tint(tokens.bg_base, 0.45))
                .border_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(tokens.text_muted)
                        .child(
                            "Check ~/.ssh/config, kubeconfig, Docker/Podman sockets, Tailscale, Ansible, and Terraform (zero network calls).",
                        ),
                )
                .child(
                    tinted_button(
                        "fleet-discover-scan-now",
                        "Scan Local",
                        tokens.accent_sage,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.source_discover_open = true;
                        let found = this.core.discover_local_sources();
                        this.push_toast(format!("Found {} local candidate(s)", found.len()));
                        cx.notify();
                    })),
                ),
        );
    } else {
        for (idx, item) in detected.iter().enumerate() {
            let accent = source_kind_accent(item.kind, tokens);
            let spec_needs_cli =
                cached_spec_for_kind(item.kind).is_some_and(|s| s.requires_cli.is_some());
            let item_clone = item.clone();
            let item_cfg_clone = item.clone();

            let action: AnyElement = if item.already_configured {
                pill_chip("Added", tokens.status_ok, tokens).into_any_element()
            } else if !item.cli_available && spec_needs_cli {
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .flex_shrink_0()
                    .child(pill_chip("CLI missing", tokens.ai_amber, tokens))
                    .child(
                        ghost_button(
                            ("fleet-discover-configure", idx),
                            "Configure",
                            tokens.text_primary,
                            tokens,
                        )
                        .on_click(cx.listener(
                            move |this, _ev, _window, cx| {
                                populate_form_from_detected(this, &item_cfg_clone);
                                cx.notify();
                            },
                        )),
                    )
                    .into_any_element()
            } else {
                primary_cta_button(("fleet-discover-enable", idx), "Enable & Sync", tokens)
                    .h(px(26.0))
                    .px(px(10.0))
                    .text_size(px(11.0))
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        let name = item_clone.suggested_name.clone();
                        match this.core.add_source_with_secrets(
                            name.clone(),
                            item_clone.kind,
                            item_clone.config.clone(),
                            true,
                        ) {
                            Ok(_) => {
                                let _ = this.core.discover_local_sources();
                                this.push_toast_with_level(
                                    ToastLevel::Success,
                                    format!("Enabled '{name}' and started sync"),
                                );
                            }
                            Err(err) => {
                                this.push_toast_with_level(
                                    ToastLevel::Error,
                                    format!("Failed to enable '{name}': {err}"),
                                );
                            }
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            };

            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .bg(tokens.tint(tokens.bg_base, 0.50))
                    .border_1()
                    .border_color(tokens.tint(accent, 0.22))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(7.0))
                                    .min_w_0()
                                    .child(pill_chip(source_kind_short(item.kind), accent, tokens))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(tokens.text_primary)
                                            .truncate()
                                            .child(item.summary.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.0))
                                    .text_color(tokens.text_muted)
                                    .truncate()
                                    .child(item.detail.clone()),
                            ),
                    )
                    .child(action),
            );
        }
    }

    div()
        .flex()
        .flex_col()
        .gap(px(7.0))
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(tokens.tint(tokens.accent_sage, 0.04))
        .border_1()
        .border_color(tokens.tint(tokens.accent_sage, 0.18))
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
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(icon("search", 12.0, tokens.accent_sage))
                        .child(section_eyebrow("LOCAL AUTO-DISCOVER", tokens))
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(tokens.text_muted)
                                .child("offline only"),
                        ),
                )
                .child(
                    ghost_button(
                        "fleet-discover-rescan-btn",
                        "Rescan",
                        tokens.text_secondary,
                        tokens,
                    )
                    .h(px(24.0))
                    .px(px(8.0))
                    .text_size(px(10.5))
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.source_discover_open = true;
                        let found = this.core.discover_local_sources();
                        this.push_toast(format!("Rescanned local sources: {} found", found.len()));
                        cx.notify();
                    })),
                ),
        )
        .child(body)
        .into_any_element()
}
