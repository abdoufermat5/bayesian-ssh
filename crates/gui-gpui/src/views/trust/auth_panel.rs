//! Local SSH keys (detailed cards + inline keygen), SSH Agent identities,
//! Kerberos ticket management (module-gated), and OIDC Ephemeral SSH CA panel.

use bssh_gui_core::trust_live::{AuthIdentitySnapshot, SshKeyDetail};
use gpui::{AnyElement, ClipboardItem, Context, FontWeight, div, prelude::*, px};
use uuid::Uuid;

use super::kerberos_oidc_panel::{render_kerberos_card, render_oidc_ca_card};
use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, icon_button, pill_chip, primary_cta_button, sculpted_card, section_eyebrow,
    status_dot, tinted_button,
};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

/// Renders the Auth & Identity tab (SSH keys + keygen + agent + optional Kerberos + OIDC CA).
pub(super) fn render_auth_panel(
    ws: &BsshWorkspace,
    auth: &AuthIdentitySnapshot,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mut col = div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .gap(px(12.0))
        .child(render_ssh_keys_card(ws, auth, tokens, cx));
    if ws.core.settings.modules.kerberos {
        col = col.child(render_kerberos_card(ws, auth, tokens, cx));
    }
    col.child(render_oidc_ca_card(auth, tokens, cx))
        .into_any_element()
}

fn render_ssh_keys_card(
    ws: &BsshWorkspace,
    auth: &AuthIdentitySnapshot,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let detailed_keys = &auth.ssh_keys_detailed;
    let fleet = &ws.core.fleet;
    let target_host = (!fleet.is_empty()).then(|| &fleet[ws.trust_copy_host_index % fleet.len()]);
    let copy_host_id = target_host.map(|h| h.id);
    let copy_host_name = target_host.map(|h| h.name.clone());

    let mut card = sculpted_card(tokens)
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
                        .child(section_eyebrow("SSH KEYS & AGENT", tokens)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(pill_chip(
                            format!("{} local", detailed_keys.len()),
                            if detailed_keys.is_empty() {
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
                            tinted_button(
                                "trust-keygen-toggle",
                                if ws.keygen_open {
                                    "Close Keygen"
                                } else {
                                    "+ Generate Key"
                                },
                                tokens.accent_sage,
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, _window, cx| {
                                    this.keygen_open = !this.keygen_open;
                                    this.keygen_focused = this.keygen_open;
                                    if this.keygen_open {
                                        this.krb_active_field = None;
                                        this.teams_passphrase_focused = false;
                                    }
                                    cx.notify();
                                },
                            )),
                        )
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
        );

    if ws.keygen_open {
        card = card.child(render_keygen_strip(ws, tokens, cx));
    }

    if let Some(host) = target_host {
        let fleet_len = fleet.len();
        card = card.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(7.0))
                .bg(tokens.bg_base)
                .border_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(icon("server", 12.0, tokens.text_muted))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(tokens.text_muted)
                                .child("Copy-ID target host:"),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tokens.text_primary)
                                .child(host.name.clone()),
                        ),
                )
                .when(fleet_len > 1, |row| {
                    row.child(
                        ghost_button(
                            "trust-copy-host-cycle",
                            "Next Host",
                            tokens.text_secondary,
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            if !this.core.fleet.is_empty() {
                                this.trust_copy_host_index =
                                    (this.trust_copy_host_index + 1) % this.core.fleet.len();
                            }
                            cx.notify();
                        })),
                    )
                }),
        );
    }

    let mut list = div()
        .id("trust-local-keys-scroll")
        .flex()
        .flex_col()
        .max_h(px(300.0))
        .gap(px(7.0))
        .overflow_y_scroll();

    if detailed_keys.is_empty() {
        list = list.child(
            div()
                .flex()
                .flex_col()
                .p(px(12.0))
                .gap(px(4.0))
                .rounded(px(8.0))
                .bg(tokens.tint(tokens.bg_base, 0.48))
                .border_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_secondary)
                        .child("No SSH keys found in ~/.ssh/*.pub"),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(tokens.text_muted)
                        .child("Click + Generate Key above to create an ed25519 or RSA keypair."),
                ),
        );
    } else {
        for (idx, key) in detailed_keys.iter().enumerate() {
            list = list.child(render_key_row(
                idx,
                key,
                copy_host_id,
                copy_host_name.as_deref(),
                tokens,
                cx,
            ));
        }
    }

    if !auth.ssh_agent_keys.is_empty() {
        list = list.child(
            div()
                .pt(px(6.0))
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

    card.child(list).into_any_element()
}

fn render_key_row(
    idx: usize,
    key: &SshKeyDetail,
    copy_host_id: Option<Uuid>,
    copy_host_name: Option<&str>,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let algo_color = if key.key_type.contains("sk-") || key.key_type.contains("ed25519") {
        tokens.status_ok
    } else if key.key_type.contains("rsa") || key.key_type.contains("dsa") {
        tokens.ai_amber
    } else {
        tokens.accent_steel
    };
    let perm_color = if key.is_secure {
        tokens.accent_sage
    } else {
        tokens.ai_amber
    };
    let pub_key = key.public_key.clone();
    let pub_path = key.public_key_path.clone();
    let priv_path = key.private_key_path.clone();
    let key_name = key.name.clone();
    let host_name = copy_host_name.unwrap_or_default().to_string();

    div()
        .id(("trust-ssh-key-row", idx))
        .flex()
        .flex_col()
        .p(px(10.0))
        .gap(px(7.0))
        .rounded(px(8.0))
        .bg(tokens.tint(tokens.bg_base, 0.50))
        .border_1()
        .border_color(tokens.border_subtle)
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
                        .gap(px(7.0))
                        .min_w_0()
                        .child(icon("key", 13.0, algo_color))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_primary)
                                .truncate()
                                .child(key.name.clone()),
                        )
                        .child(pill_chip(key.key_type.clone(), algo_color, tokens))
                        .child(pill_chip(
                            key.private_key_permission.clone(),
                            perm_color,
                            tokens,
                        )),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(tokens.text_muted)
                        .truncate()
                        .child(truncate_fingerprint(&key.fingerprint)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .gap(px(6.0))
                .child(
                    ghost_button(
                        ("trust-key-copy", idx),
                        "Copy Pubkey",
                        tokens.text_secondary,
                        tokens,
                    )
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(pub_key.clone()));
                        this.push_toast(format!("Copied public key for {key_name}"));
                        cx.notify();
                    })),
                )
                .when_some(priv_path, |row, pp| {
                    row.child(
                        tinted_button(
                            ("trust-key-agent", idx),
                            "Add to Agent",
                            tokens.accent_steel,
                            tokens,
                        )
                        .on_click(cx.listener(
                            move |this, _ev, _window, cx| {
                                this.core.trust.add_key_to_agent(pp.clone());
                                this.push_toast("Requested adding key to SSH agent");
                                cx.notify();
                            },
                        )),
                    )
                })
                .when_some(copy_host_id, |row, hid| {
                    row.child(
                        tinted_button(
                            ("trust-key-copy-id", idx),
                            "Copy-ID",
                            tokens.accent_sage,
                            tokens,
                        )
                        .on_click(cx.listener(
                            move |this, _ev, _window, cx| {
                                this.core.copy_ssh_key_to_host(pub_path.clone(), hid);
                                this.push_toast(format!("Deploying public key to {host_name}"));
                                cx.notify();
                            },
                        )),
                    )
                }),
        )
        .into_any_element()
}

fn render_keygen_strip(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mut type_pills = div().flex().flex_row().items_center().gap(px(4.0));
    for (idx, label) in [(0usize, "ed25519"), (1usize, "rsa")] {
        let active = ws.keygen_type_index == idx;
        type_pills = type_pills.child(
            div()
                .id(("trust-keygen-type", idx))
                .px(px(9.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .font_family(FONT_MONO)
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .bg(if active {
                    tokens.tint(tokens.accent_sage, 0.16)
                } else {
                    tokens.tint(tokens.text_primary, 0.04)
                })
                .border_1()
                .border_color(if active {
                    tokens.accent_sage
                } else {
                    tokens.border_subtle
                })
                .text_color(if active {
                    tokens.accent_sage
                } else {
                    tokens.text_secondary
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.keygen_type_index = idx;
                    cx.notify();
                }))
                .child(label),
        );
    }

    div()
        .flex()
        .flex_col()
        .p(px(12.0))
        .gap(px(9.0))
        .rounded(px(9.0))
        .bg(tokens.bg_base)
        .border_1()
        .border_color(tokens.tint(tokens.accent_sage, 0.32))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(section_eyebrow("GENERATE SSH KEYPAIR", tokens))
                .child(type_pills),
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
                            "trust-keygen-name",
                            &ws.keygen_name_field,
                            ws.keygen_focused,
                            Some("key"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.keygen_focused = true;
                            this.krb_active_field = None;
                            this.teams_passphrase_focused = false;
                            cx.notify();
                        })),
                    ),
                )
                .child(
                    ghost_button(
                        "trust-keygen-cancel",
                        "Cancel",
                        tokens.text_secondary,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.keygen_open = false;
                        this.keygen_focused = false;
                        this.keygen_name_field.clear();
                        cx.notify();
                    })),
                )
                .child(
                    primary_cta_button("trust-keygen-submit", "Generate", tokens).on_click(
                        cx.listener(|this, _ev, _window, cx| {
                            let name = this.keygen_name_field.value.trim().to_string();
                            if name.is_empty() {
                                this.push_toast("Enter a key name before generating");
                                cx.notify();
                                return;
                            }
                            let key_type = if this.keygen_type_index == 0 {
                                "ed25519"
                            } else {
                                "rsa"
                            };
                            let comment = format!("{name}@bayesian-ssh");
                            this.core.trust.generate_ssh_key(
                                name.clone(),
                                key_type.to_string(),
                                comment,
                            );
                            this.keygen_name_field.clear();
                            this.keygen_open = false;
                            this.keygen_focused = false;
                            this.push_toast(format!("Generating {key_type} key '{name}'"));
                            cx.notify();
                        }),
                    ),
                ),
        )
        .into_any_element()
}

fn truncate_fingerprint(fp: &str) -> String {
    if fp.chars().count() > 28 {
        let prefix: String = fp.chars().take(25).collect();
        format!("{prefix}…")
    } else {
        fp.to_string()
    }
}
