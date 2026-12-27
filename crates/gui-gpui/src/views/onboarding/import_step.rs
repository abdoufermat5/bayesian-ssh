//! Fleet connection and `~/.ssh/config` import onboarding step (step 1).

use bssh_gui_core::events::ToastLevel;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{pill_chip, primary_cta_button};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, shadow_card};

pub(super) fn render_step_fleet(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let (ssh_path, preview_count) = &ws.onboarding_ssh_preview;
    let host_count = ws.core.fleet.len();
    let hover_wash = tokens.hover_wash();

    let import_card = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .justify_between()
        .p(px(18.0))
        .gap(px(14.0))
        .rounded(px(16.0))
        .bg(tokens.card_bg())
        .border_1()
        .border_color(if *preview_count > 0 {
            tokens.tint(tokens.accent_sage, 0.36)
        } else {
            tokens.card_border()
        })
        .shadow(shadow_card())
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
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
                                .justify_center()
                                .w(px(32.0))
                                .h(px(32.0))
                                .rounded(px(10.0))
                                .bg(tokens.tint(tokens.accent_sage, 0.16))
                                .border_1()
                                .border_color(tokens.tint(tokens.accent_sage, 0.36))
                                .child(icon("download", 16.0, tokens.accent_sage)),
                        )
                        .child(pill_chip(
                            if *preview_count > 0 {
                                format!("{preview_count} detected")
                            } else {
                                "Not found".to_string()
                            },
                            if *preview_count > 0 {
                                tokens.status_ok
                            } else {
                                tokens.text_muted
                            },
                            tokens,
                        )),
                )
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child("Import ~/.ssh/config"),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .truncate()
                        .child(ssh_path.display().to_string()),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(tokens.text_secondary)
                        .child(
                            "Reads Host aliases, users, ports, identity keys, and ProxyJump bastions into your local workspace database.",
                        ),
                ),
        )
        .child(
            primary_cta_button(
                "onboarding-import-ssh-btn",
                if *preview_count > 0 {
                    format!("Import {preview_count} Hosts")
                } else {
                    "Retry ~/.ssh/config Scan".to_string()
                },
                tokens,
            )
            .on_click(cx.listener(|this, _ev, _window, cx| {
                this.onboarding_ssh_preview = this.core.ssh_config_preview();
                match this.core.import_ssh_config() {
                    Ok(0) => {
                        this.push_toast_with_level(
                            ToastLevel::Info,
                            "SSH config scanned: all hosts are already in this workspace",
                        );
                    }
                    Ok(n) => {
                        this.push_toast_with_level(
                            ToastLevel::Success,
                            format!("Imported {n} SSH host(s): ready in {}", this.core.active_workspace),
                        );
                    }
                    Err(err) => {
                        this.push_toast_with_level(
                            ToastLevel::Warning,
                            format!("SSH config import: {err}"),
                        );
                    }
                }
                cx.notify();
            })),
        );

    let manual_card = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .justify_between()
        .p(px(18.0))
        .gap(px(14.0))
        .rounded(px(16.0))
        .bg(tokens.card_bg())
        .border_1()
        .border_color(tokens.card_border())
        .shadow(shadow_card())
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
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
                                .justify_center()
                                .w(px(32.0))
                                .h(px(32.0))
                                .rounded(px(10.0))
                                .bg(tokens.tint(tokens.accent_steel, 0.16))
                                .border_1()
                                .border_color(tokens.tint(tokens.accent_steel, 0.36))
                                .child(icon("server", 16.0, tokens.accent_steel)),
                        )
                        .child(pill_chip(
                            format!("{host_count} saved"),
                            if host_count > 0 {
                                tokens.status_ok
                            } else {
                                tokens.text_secondary
                            },
                            tokens,
                        )),
                )
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child("Add a Host Manually"),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(tokens.text_secondary)
                        .child(
                            "Register an SSH server, bastion jump host, or tagged production target. You can also start immediately with a local GPU shell.",
                        ),
                ),
        )
        .child(
            div()
                .id("onboarding-add-manual-btn")
                .flex()
                .flex_row()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .h(px(34.0))
                .px(px(14.0))
                .rounded_full()
                .bg(tokens.bg_elevated)
                .border_1()
                .border_color(tokens.border_strong)
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tokens.text_primary)
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.open_add_host_modal();
                    cx.notify();
                }))
                .child(icon("plus", 13.0, tokens.text_primary))
                .child("Add SSH Connection"),
        );

    div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(18.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child("Populate your Live PQC Mesh"),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(tokens.text_secondary)
                        .child(
                            "Import existing SSH hosts in one click or add your first connection manually.",
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(14.0))
                .w_full()
                .child(import_card)
                .child(manual_card),
        )
        .into_any_element()
}
