//! Disconnected remote SFTP pane: host picker and connect CTA.

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use bssh_gui_core::sftp::RemoteSftpSnapshot;
use gpui::{AnyElement, ClickEvent, Context, FontWeight, div, prelude::*, px};
use uuid::Uuid;

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, pqc_badge, primary_cta_button, sculpted_card, section_eyebrow,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, platform_shortcut};

use super::error_banner;

pub(super) fn render_disconnected_remote_pane(
    ws: &BsshWorkspace,
    snap: &RemoteSftpSnapshot,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let hover_wash = tokens.hover_wash();
    let active_remote_uri = ws
        .active_session()
        .filter(|s| !s.host_uri.starts_with("local://"))
        .map(|s| s.host_uri);

    let default_host_id: Option<Uuid> = ws
        .sftp_selected_host_id
        .filter(|id| ws.core.fleet.iter().any(|h| h.id == *id))
        .or_else(|| {
            active_remote_uri.as_deref().and_then(|uri| {
                ws.core
                    .fleet
                    .iter()
                    .find(|h| h.host_uri == uri)
                    .map(|h| h.id)
            })
        })
        .or_else(|| ws.core.fleet.first().map(|h| h.id));

    let body = if ws.core.fleet.is_empty() {
        div()
            .flex().flex_col().flex_1().items_center().justify_center().p(px(28.0)).gap(px(12.0))
            .child(
                div().flex().items_center().justify_center().w(px(44.0)).h(px(44.0)).rounded(px(12.0))
                    .bg(tokens.tint(tokens.text_primary, 0.05)).border_1().border_color(tokens.border_subtle)
                    .child(icon("globe", 20.0, tokens.text_muted)),
            )
            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).text_color(tokens.text_primary).child("No saved SSH hosts for SFTP"))
            .child(div().max_w(px(360.0)).text_size(px(11.5)).text_color(tokens.text_secondary).text_center().child(platform_shortcut(
                "Add a host in Fleet or press ⌘K Spotlight to connect and transfer remote files over SFTP.",
                "Add a host in Fleet or press ^⇧P Spotlight to connect and transfer remote files over SFTP.",
            )))
            .child(
                div().flex().flex_row().items_center().gap(px(8.0))
                    .child(primary_cta_button("sftp-open-fleet", "Browse Fleet", tokens).on_click(cx.listener(|this, _ev, _window, cx| {
                        this.core.set_mode(WorkspaceMode::Fleet);
                        cx.notify();
                    })))
                    .child(ghost_button(
                        "sftp-open-spotlight",
                        platform_shortcut("Quick Connect (⌘K)", "Quick Connect (^⇧P)"),
                        tokens.text_secondary,
                        tokens,
                    ).on_click(cx.listener(|this, _ev, _window, cx| {
                        this.toggle_overlay(OverlayKind::Spotlight);
                        cx.notify();
                    }))),
            )
            .into_any_element()
    } else {
        let mut host_list = div()
            .id("sftp-host-picker-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(5.0))
            .overflow_y_scroll();

        for (idx, host) in ws.core.fleet.iter().enumerate() {
            let host_id = host.id;
            let host_name = host.name.clone();
            let is_selected = default_host_id == Some(host_id);
            host_list = host_list.child(
                div()
                    .id(("sftp-host-option", idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(10.0))
                    .py(px(8.0))
                    .gap(px(8.0))
                    .rounded(px(8.0))
                    .bg(if is_selected {
                        tokens.tint(tokens.accent_steel, 0.14)
                    } else {
                        tokens.tint(tokens.bg_base, 0.48)
                    })
                    .border_1()
                    .border_color(if is_selected {
                        tokens.accent_steel
                    } else {
                        tokens.border_subtle
                    })
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_wash))
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _window, cx| {
                        this.sftp_selected_host_id = Some(host_id);
                        if ev.click_count() >= 2 {
                            if let Err(err) = this.core.connect_sftp_for_host(host_id) {
                                this.push_toast(format!(
                                    "SFTP connect failed ({host_name}): {err}"
                                ));
                            } else {
                                this.selected_remote_file = None;
                            }
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(icon("server", 12.5, tokens.accent_steel))
                                    .child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(tokens.text_primary)
                                            .truncate()
                                            .child(host.name.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.0))
                                    .text_color(tokens.text_muted)
                                    .truncate()
                                    .child(host.host_uri.clone()),
                            ),
                    )
                    .child(pqc_badge(&host.pqc, tokens)),
            );
        }

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(px(14.0))
            .gap(px(10.0))
            .when_some(snap.last_error.as_deref(), |el, err| {
                el.child(error_banner(err, tokens))
            })
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(tokens.text_secondary)
                    .child(
                        "Select a fleet host to open a live SFTP channel (or double-click a host):",
                    ),
            )
            .child(host_list)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .pt(px(4.0))
                    .child(
                        ghost_button(
                            "sftp-open-fleet-alt",
                            "Manage Fleet",
                            tokens.text_secondary,
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.core.set_mode(WorkspaceMode::Fleet);
                            cx.notify();
                        })),
                    )
                    .when_some(default_host_id, |el, target_id| {
                        el.child(
                            primary_cta_button("sftp-connect-host", "Connect SFTP", tokens)
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
                                    this.sftp_selected_host_id = Some(target_id);
                                    if let Err(err) = this.core.connect_sftp_for_host(target_id) {
                                        this.push_toast(format!("SFTP connect failed: {err}"));
                                    } else {
                                        this.selected_remote_file = None;
                                    }
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .into_any_element()
    };

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(14.0))
                .py(px(10.0))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(icon("globe", 14.0, tokens.text_muted))
                        .child(section_eyebrow("REMOTE SFTP", tokens)),
                )
                .child(if snap.loading {
                    pill_chip("Connecting…", tokens.ai_amber, tokens)
                } else {
                    pill_chip("Disconnected", tokens.text_muted, tokens)
                }),
        )
        .child(body)
        .into_any_element()
}

pub(super) fn centered_notice(
    icon_name: &'static str,
    msg: &'static str,
    color: gpui::Rgba,
    tokens: &PaletteTokens,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .items_center()
        .justify_center()
        .py(px(36.0))
        .gap(px(8.0))
        .child(icon(icon_name, 19.0, color))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(tokens.text_muted)
                .child(msg),
        )
        .into_any_element()
}
