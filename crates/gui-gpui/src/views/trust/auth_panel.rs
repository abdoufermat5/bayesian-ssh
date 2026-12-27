//! Local SSH keys, SSH Agent identities, Kerberos ticket status, and OIDC Ephemeral SSH CA panel.

use bssh_gui_core::trust_live::AuthIdentitySnapshot;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, icon_button, pill_chip, primary_cta_button, sculpted_card, section_eyebrow,
    status_dot, tinted_button,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

/// Renders the Auth & Identity column (SSH keys + agent + Kerberos + OIDC Ephemeral SSH CA).
pub(super) fn render_auth_panel(
    ws: &BsshWorkspace,
    auth: &AuthIdentitySnapshot,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(12.0))
        .child(render_keys_and_kerberos_card(ws, auth, tokens, cx))
        .child(render_oidc_ca_card(auth, tokens, cx))
        .into_any_element()
}

fn render_keys_and_kerberos_card(
    ws: &BsshWorkspace,
    auth: &AuthIdentitySnapshot,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let local_keys = &ws.core.local_ssh_keys;

    let mut list = div()
        .id("trust-local-keys-scroll")
        .flex()
        .flex_col()
        .max_h(px(164.0))
        .gap(px(6.0))
        .overflow_y_scroll();

    if local_keys.is_empty() {
        list = list.child(
            div()
                .flex()
                .flex_col()
                .p(px(10.0))
                .gap(px(3.0))
                .rounded(px(8.0))
                .bg(tokens.tint(tokens.bg_base, 0.48))
                .border_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_secondary)
                        .child("No public keys found in ~/.ssh/*.pub"),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(tokens.text_muted)
                        .child("Generate one with: ssh-keygen -t ed25519"),
                ),
        );
    } else {
        for (filename, algorithm) in local_keys {
            let algo_color = if algorithm.contains("sk-") || algorithm.contains("ed25519") {
                tokens.status_ok
            } else if algorithm.contains("rsa") || algorithm.contains("dsa") {
                tokens.ai_amber
            } else {
                tokens.accent_steel
            };

            list = list.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(10.0))
                    .py(px(6.5))
                    .rounded(px(8.0))
                    .bg(tokens.tint(tokens.bg_base, 0.50))
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .min_w_0()
                            .child(icon("key", 13.0, algo_color))
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(tokens.text_primary)
                                    .truncate()
                                    .child(filename.clone()),
                            ),
                    )
                    .child(pill_chip(algorithm.clone(), algo_color, tokens)),
            );
        }
    }

    // SSH Agent loaded keys
    if !auth.ssh_agent_keys.is_empty() {
        list = list.child(
            div()
                .pt(px(4.0))
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tokens.text_muted)
                .child("SSH AGENT LOADED"),
        );
        for agent_key in &auth.ssh_agent_keys {
            list = list.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(7.0))
                    .px(px(10.0))
                    .py(px(5.5))
                    .rounded(px(7.0))
                    .bg(tokens.tint(tokens.accent_sage, 0.08))
                    .border_1()
                    .border_color(tokens.tint(tokens.accent_sage, 0.24))
                    .child(status_dot(tokens.status_ok, 4.5))
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(10.5))
                            .text_color(tokens.text_secondary)
                            .truncate()
                            .child(agent_key.clone()),
                    ),
            );
        }
    }

    let krb_color = if auth.kerberos_valid {
        tokens.status_ok
    } else {
        tokens.text_muted
    };

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .p(px(16.0))
        .gap(px(10.0))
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
                        .gap(px(8.0))
                        .child(icon("key", 14.0, tokens.accent_sage))
                        .child(section_eyebrow("SSH KEYS · AGENT · KERBEROS", tokens)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(pill_chip(
                            format!("{} local", local_keys.len()),
                            if local_keys.is_empty() {
                                tokens.text_muted
                            } else {
                                tokens.accent_sage
                            },
                            tokens,
                        ))
                        .child(pill_chip(
                            format!("{} agent", auth.ssh_agent_keys.len()),
                            if auth.ssh_agent_keys.is_empty() {
                                tokens.text_muted
                            } else {
                                tokens.accent_steel
                            },
                            tokens,
                        ))
                        .child(
                            icon_button(
                                "trust-auth-refresh-icon",
                                "refresh",
                                tokens.text_secondary,
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, _window, cx| {
                                    this.core.trust.refresh_auth_status();
                                    cx.notify();
                                },
                            )),
                        ),
                ),
        )
        .child(list)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(10.0))
                .py(px(7.0))
                .gap(px(8.0))
                .rounded(px(8.0))
                .bg(tokens.bg_base)
                .border_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .min_w_0()
                        .child(status_dot(krb_color, 5.0))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.5))
                                .text_color(tokens.text_primary)
                                .truncate()
                                .child(
                                    auth.kerberos_principal.clone().unwrap_or_else(|| {
                                        "Kerberos: no active ticket".to_string()
                                    }),
                                ),
                        ),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(tokens.text_muted)
                        .truncate()
                        .child(auth.kerberos_detail.clone()),
                ),
        )
        .into_any_element()
}

fn render_oidc_ca_card(
    auth: &AuthIdentitySnapshot,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let status_pill = if auth.oidc_ca_configured {
        pill_chip("Configured", tokens.accent_steel, tokens)
    } else {
        pill_chip("Not configured", tokens.text_muted, tokens)
    };

    let request_btn = if auth.oidc_ca_configured {
        primary_cta_button("trust-oidc-request", "Request Cert", tokens)
    } else {
        tinted_button(
            "trust-oidc-request",
            "Request Cert",
            tokens.accent_steel,
            tokens,
        )
    }
    .on_click(cx.listener(|this, _ev, _window, cx| {
        this.core.trust.request_oidc_cert(None);
        this.push_toast("Requested ephemeral OIDC SSH certificate");
        cx.notify();
    }));

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .p(px(16.0))
        .gap(px(10.0))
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
                        .gap(px(8.0))
                        .child(icon("shield", 14.0, tokens.accent_steel))
                        .child(section_eyebrow("OIDC EPHEMERAL SSH CA", tokens)),
                )
                .child(status_pill),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(tokens.text_secondary)
                .child(auth.oidc_ca_status.clone()),
        )
        .when_some(auth.oidc_cert_valid_until.clone(), |el, valid_until| {
            el.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(7.0))
                    .bg(tokens.tint(tokens.status_ok, 0.09))
                    .border_1()
                    .border_color(tokens.tint(tokens.status_ok, 0.26))
                    .child(icon("check", 12.0, tokens.status_ok))
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(10.5))
                            .text_color(tokens.status_ok)
                            .child(format!("Certificate valid until {valid_until}")),
                    ),
            )
        })
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .child(
                    ghost_button(
                        "trust-oidc-refresh",
                        "Refresh",
                        tokens.text_secondary,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.core.trust.refresh_auth_status();
                        cx.notify();
                    })),
                )
                .child(request_btn),
        )
        .into_any_element()
}
