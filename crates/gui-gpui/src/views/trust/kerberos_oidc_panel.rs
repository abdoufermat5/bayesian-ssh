//! Kerberos ticket management (kinit/krenew) and OIDC Ephemeral SSH CA cards.

use bssh_gui_core::trust_live::AuthIdentitySnapshot;
use gpui::{AnyElement, Context, div, prelude::*, px};

use super::render_masked_field;
use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, primary_cta_button, sculpted_card, section_eyebrow, status_dot,
    tinted_button,
};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_kerberos_card(
    ws: &BsshWorkspace,
    auth: &AuthIdentitySnapshot,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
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
                        .child(status_dot(krb_color, 6.0))
                        .child(section_eyebrow("KERBEROS TICKET (GSSAPI)", tokens)),
                )
                .child(pill_chip(
                    if auth.kerberos_valid {
                        "Active Ticket"
                    } else {
                        "No Ticket"
                    },
                    krb_color,
                    tokens,
                )),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(8.0))
                .bg(tokens.bg_base)
                .border_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(tokens.text_primary)
                        .truncate()
                        .child(
                            auth.kerberos_principal
                                .clone()
                                .unwrap_or_else(|| "No active principal".to_string()),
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
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div().flex_1().min_w_0().child(
                        render_text_field(
                            "trust-krb-principal",
                            &ws.krb_principal_field,
                            ws.krb_active_field == Some(0),
                            Some("key"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.krb_active_field = Some(0);
                            this.keygen_focused = false;
                            this.teams_passphrase_focused = false;
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
                )
                .child(
                    div().flex_1().min_w_0().child(
                        render_masked_field(
                            "trust-krb-password",
                            &ws.krb_password_field,
                            ws.krb_active_field == Some(1),
                            Some("lock"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.krb_active_field = Some(1);
                            this.keygen_focused = false;
                            this.teams_passphrase_focused = false;
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .child(
                    ghost_button(
                        "trust-krb-renew",
                        "Renew (krenew)",
                        tokens.text_secondary,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.core.trust.kerberos_renew();
                        this.push_toast("Requested Kerberos ticket renewal (krenew)");
                        cx.notify();
                    })),
                )
                .child(
                    primary_cta_button("trust-krb-acquire", "Acquire Ticket (kinit)", tokens)
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            let principal = this.krb_principal_field.value.trim().to_string();
                            let password = this.krb_password_field.value.clone();
                            this.krb_password_field.clear();
                            if principal.is_empty() {
                                this.push_toast("Enter a Kerberos principal");
                                cx.notify();
                                return;
                            }
                            this.core.trust.kerberos_acquire(principal, password);
                            this.push_toast("Acquiring Kerberos ticket (kinit)");
                            cx.notify();
                        })),
                ),
        )
        .into_any_element()
}

pub(super) fn render_oidc_ca_card(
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
