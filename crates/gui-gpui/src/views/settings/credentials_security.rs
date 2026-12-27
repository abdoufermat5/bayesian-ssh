//! Credentials & Security settings: PQC transport policy and encrypted password vault.

use bssh_gui_core::events::ToastLevel;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, primary_cta_button, sculpted_card, section_eyebrow, tinted_button,
};
use crate::components::text_input::{TextFieldState, render_text_field};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, PqcPolicy, icon};

fn masked_field_view(state: &TextFieldState) -> TextFieldState {
    let char_count = state.value.chars().count();
    TextFieldState {
        value: "•".repeat(char_count),
        cursor: state.cursor.min(char_count),
        placeholder: state.placeholder.clone(),
    }
}

pub(super) fn render_pqc_policy_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mut policy_row = div().flex().flex_row().flex_wrap().gap(px(10.0)).w_full();
    for (idx, policy) in PqcPolicy::ALL.into_iter().enumerate() {
        let is_active = ws.pqc_policy == policy;
        let hover_wash = tokens.hover_wash();
        policy_row = policy_row.child(
            div()
                .id(("settings-pqc-policy", idx))
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(185.0))
                .p(px(14.0))
                .gap(px(6.0))
                .rounded(px(11.0))
                .bg(if is_active {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.bg_base, 0.50)
                })
                .border_1()
                .border_color(if is_active {
                    tokens.status_ok
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.pqc_policy = policy;
                    this.persist_settings();
                    this.push_toast(format!("PQC policy set to {}", policy.label()));
                    cx.notify();
                }))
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
                                .gap(px(6.0))
                                .child(icon(
                                    "shield",
                                    13.0,
                                    if is_active {
                                        tokens.status_ok
                                    } else {
                                        tokens.text_muted
                                    },
                                ))
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if is_active {
                                            tokens.status_ok
                                        } else {
                                            tokens.text_primary
                                        })
                                        .child(policy.label()),
                                ),
                        )
                        .when(is_active, |el| {
                            el.child(pill_chip("ACTIVE", tokens.status_ok, tokens))
                        }),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(tokens.text_secondary)
                        .child(policy.summary()),
                ),
        );
    }

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .p(px(18.0))
        .gap(px(14.0))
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
                        .child(icon("shield", 14.0, tokens.status_ok))
                        .child(section_eyebrow("POST-QUANTUM TRANSPORT POLICY", tokens)),
                )
                .child(pill_chip("mlkem768x25519-sha256", tokens.status_ok, tokens)),
        )
        .child(policy_row)
        .into_any_element()
}

pub(super) fn render_vault_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let vault = &ws.core.vault_status;
    let (status_label, status_color, status_icon) = if vault.env_unlocked {
        ("ENV UNLOCKED", tokens.accent_steel, "unlock")
    } else if vault.unlocked {
        ("UNLOCKED", tokens.status_ok, "unlock")
    } else {
        ("LOCKED", tokens.ai_amber, "lock")
    };

    let masked_pass = masked_field_view(&ws.vault_passphrase_field);
    let masked_secret = masked_field_view(&ws.vault_secret_field);

    let mut card = sculpted_card(tokens)
        .flex()
        .flex_col()
        .p(px(18.0))
        .gap(px(12.0))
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
                        .child(icon(status_icon, 14.0, status_color))
                        .child(section_eyebrow("ENCRYPTED PASSWORD VAULT", tokens)),
                )
                .child(pill_chip(status_label, status_color, tokens)),
        )
        .when_some(vault.last_error.clone(), |el, err| {
            el.child(
                div()
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .bg(tokens.tint(tokens.status_err, 0.10))
                    .border_1()
                    .border_color(tokens.tint(tokens.status_err, 0.30))
                    .text_size(px(11.0))
                    .text_color(tokens.status_err)
                    .child(err),
            )
        })
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .w_full()
                .child(
                    div().flex_1().min_w_0().child(
                        render_text_field(
                            "settings-vault-passphrase",
                            &masked_pass,
                            ws.vault_passphrase_focused,
                            Some("key"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.vault_passphrase_focused = true;
                            this.vault_secret_focused = false;
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
                )
                .child(if vault.unlocked {
                    tinted_button(
                        "settings-vault-lock-btn",
                        "Lock Vault",
                        tokens.ai_amber,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.core.lock_credential_vault();
                        this.vault_secret_field.clear();
                        this.vault_secret_focused = false;
                        this.push_toast("Credential vault locked");
                        cx.notify();
                    }))
                    .into_any_element()
                } else {
                    primary_cta_button("settings-vault-unlock-btn", "Unlock Vault", tokens)
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            let pass = this.vault_passphrase_field.value.clone();
                            match this.core.unlock_credential_vault(&pass) {
                                Ok(()) => {
                                    this.vault_passphrase_field.clear();
                                    this.vault_passphrase_focused = false;
                                    this.push_toast_with_level(
                                        ToastLevel::Success,
                                        "Credential vault unlocked",
                                    );
                                }
                                Err(err) => {
                                    this.push_toast_with_level(
                                        ToastLevel::Error,
                                        format!("Failed to unlock vault: {err}"),
                                    );
                                }
                            }
                            cx.notify();
                        }))
                        .into_any_element()
                }),
        );

    if vault.unlocked {
        let fleet = &ws.core.fleet;
        if let Some(selected_host) = fleet.get(ws.vault_host_index % fleet.len().max(1)) {
            let host_id = selected_host.id;
            let host_label = format!("{} ({})", selected_host.name, selected_host.host_uri);
            let is_bastion = ws.vault_is_bastion;
            let host_count = fleet.len();

            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .pt(px(10.0))
                    .border_t_1()
                    .border_color(tokens.border_subtle)
                    .child(section_eyebrow("STORE HOST PASSWORD", tokens))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                ghost_button(
                                    "settings-vault-host-cycle",
                                    host_label,
                                    tokens.text_primary,
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    move |this, _ev, _window, cx| {
                                        if host_count > 0 {
                                            this.vault_host_index =
                                                (this.vault_host_index + 1) % host_count;
                                        }
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                ghost_button(
                                    "settings-vault-bastion-toggle",
                                    if is_bastion { "Bastion" } else { "Target" },
                                    if is_bastion {
                                        tokens.accent_steel
                                    } else {
                                        tokens.accent_sage
                                    },
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    |this, _ev, _window, cx| {
                                        this.vault_is_bastion = !this.vault_is_bastion;
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.0))
                            .w_full()
                            .child(
                                div().flex_1().min_w_0().child(
                                    render_text_field(
                                        "settings-vault-secret",
                                        &masked_secret,
                                        ws.vault_secret_focused,
                                        Some("lock"),
                                        tokens,
                                    )
                                    .on_click(cx.listener(
                                        |this, _ev, window, cx| {
                                            this.vault_secret_focused = true;
                                            this.vault_passphrase_focused = false;
                                            window.focus(&this.focus_handle, cx);
                                            cx.notify();
                                        },
                                    )),
                                ),
                            )
                            .child(
                                primary_cta_button(
                                    "settings-vault-store-btn",
                                    "Store Password",
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    move |this, _ev, _window, cx| {
                                        let secret = this.vault_secret_field.value.clone();
                                        let bastion = this.vault_is_bastion;
                                        match this.core.set_host_password(host_id, &secret, bastion)
                                        {
                                            Ok(()) => {
                                                this.vault_secret_field.clear();
                                                this.vault_secret_focused = false;
                                                this.push_toast_with_level(
                                                    ToastLevel::Success,
                                                    "Stored encrypted host password",
                                                );
                                            }
                                            Err(err) => {
                                                this.push_toast_with_level(
                                                    ToastLevel::Error,
                                                    format!("Failed to store password: {err}"),
                                                );
                                            }
                                        }
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            );
        } else {
            card = card.child(
                div()
                    .pt(px(6.0))
                    .text_size(px(11.0))
                    .text_color(tokens.text_muted)
                    .child("Add a host to the fleet before storing per-host credentials."),
            );
        }
    }

    if !vault.stored_ids.is_empty() {
        let mut stored_list = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .pt(px(10.0))
            .border_t_1()
            .border_color(tokens.border_subtle)
            .child(section_eyebrow("STORED CREDENTIALS", tokens));

        for (idx, stored_id) in vault.stored_ids.iter().copied().enumerate() {
            let label = ws
                .core
                .fleet
                .iter()
                .find(|h| h.id == stored_id)
                .map_or_else(
                    || format!("host-{}", &stored_id.to_string()[..8]),
                    |h| format!("{} ({})", h.name, h.host_uri),
                );
            stored_list = stored_list.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(12.0))
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .bg(tokens.tint(tokens.bg_base, 0.50))
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(icon("key", 12.5, tokens.accent_sage))
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(11.5))
                                    .text_color(tokens.text_primary)
                                    .child(label),
                            ),
                    )
                    .child(
                        tinted_button(
                            ("settings-vault-forget", idx),
                            "Forget",
                            tokens.status_err,
                            tokens,
                        )
                        .on_click(cx.listener(
                            move |this, _ev, _window, cx| {
                                match this.core.forget_host_password(stored_id) {
                                    Ok(true) => this.push_toast("Removed stored credential"),
                                    Ok(false) => this.push_toast("No stored credential found"),
                                    Err(err) => this.push_toast_with_level(
                                        ToastLevel::Error,
                                        format!("Failed to remove credential: {err}"),
                                    ),
                                }
                                cx.notify();
                            },
                        )),
                    ),
            );
        }
        card = card.child(stored_list);
    }

    card.into_any_element()
}
