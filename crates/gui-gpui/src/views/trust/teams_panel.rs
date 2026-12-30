//! Teams E2E Vault unlock/lock/sync, pending device approvals, and Hash-Chained Audit cards.

use bssh_gui_core::trust_live::TeamsVaultSnapshot;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::render_masked_field;
use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, primary_cta_button, sculpted_card, section_eyebrow, status_dot,
    tinted_button,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

/// Renders the Teams E2E Vault tab (unlock/sync + pending devices + audit hash chain).
pub(super) fn render_teams_panel(
    ws: &BsshWorkspace,
    teams: &TeamsVaultSnapshot,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mut col = div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .gap(px(12.0))
        .child(render_teams_vault_card(ws, teams, tokens, cx));

    if teams.configured && teams.unlocked && !teams.pending_devices.is_empty() {
        col = col.child(render_pending_devices_card(teams, tokens, cx));
    }

    col = col.child(render_audit_chain_card(teams, tokens, cx));
    col.into_any_element()
}

fn render_teams_vault_card(
    ws: &BsshWorkspace,
    teams: &TeamsVaultSnapshot,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let vault_badge = if !teams.configured {
        pill_chip("Not configured", tokens.text_muted, tokens)
    } else if teams.unlocked {
        pill_chip("Unlocked · Zero-knowledge", tokens.status_ok, tokens)
    } else {
        pill_chip("Locked · Zero-knowledge", tokens.ai_amber, tokens)
    };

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
                        .child(icon(
                            if teams.unlocked { "unlock" } else { "lock" },
                            14.0,
                            if teams.unlocked {
                                tokens.status_ok
                            } else {
                                tokens.accent_sage
                            },
                        ))
                        .child(section_eyebrow("TEAMS E2E VAULT", tokens)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .when(teams.configured, |row| {
                            row.child(pill_chip(
                                format!("{} shared", teams.shared_count),
                                tokens.accent_steel,
                                tokens,
                            ))
                        })
                        .child(vault_badge),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .p(px(10.0))
                .gap(px(5.0))
                .rounded(px(8.0))
                .bg(tokens.bg_base)
                .border_1()
                .border_color(tokens.border_subtle)
                .child(kv_row(
                    "TEAM",
                    teams.team_name.clone().unwrap_or_else(|| "—".to_string()),
                    tokens.text_primary,
                    tokens,
                ))
                .child(kv_row(
                    "TEAM ID",
                    teams
                        .team_id
                        .map(|id| id.to_string())
                        .unwrap_or_else(|| "—".to_string()),
                    tokens.text_secondary,
                    tokens,
                ))
                .child(kv_row(
                    "RELAY",
                    teams
                        .server_url
                        .clone()
                        .unwrap_or_else(|| "Not linked".to_string()),
                    tokens.text_secondary,
                    tokens,
                ))
                .child(kv_row(
                    "SYNC",
                    teams.last_sync_status.clone(),
                    tokens.text_secondary,
                    tokens,
                )),
        );

    if teams.configured && !teams.unlocked {
        card = card.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div().flex_1().min_w_0().child(
                        render_masked_field(
                            "trust-teams-passphrase",
                            &ws.teams_passphrase_field,
                            ws.teams_passphrase_focused,
                            Some("lock"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.teams_passphrase_focused = true;
                            this.keygen_focused = false;
                            this.krb_active_field = None;
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
                )
                .child(
                    ghost_button(
                        "trust-teams-refresh",
                        "Refresh",
                        tokens.text_secondary,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.core.trust.refresh_teams_status();
                        cx.notify();
                    })),
                )
                .child(
                    primary_cta_button("trust-teams-unlock", "Unlock Vault", tokens).on_click(
                        cx.listener(|this, _ev, _window, cx| {
                            let pass = this.teams_passphrase_field.value.clone();
                            this.teams_passphrase_field.clear();
                            if pass.is_empty() {
                                this.push_toast("Enter your Teams vault passphrase");
                                cx.notify();
                                return;
                            }
                            this.core.trust.unlock_teams_vault(pass);
                            this.push_toast("Unlocking Teams E2E vault");
                            cx.notify();
                        }),
                    ),
                ),
        );
    } else if teams.configured && teams.unlocked {
        card = card.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .child(
                    ghost_button(
                        "trust-teams-refresh",
                        "Refresh",
                        tokens.text_secondary,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.core.trust.refresh_teams_status();
                        cx.notify();
                    })),
                )
                .child(
                    tinted_button("trust-teams-lock", "Lock Vault", tokens.ai_amber, tokens)
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.core.trust.lock_teams_vault();
                            this.push_toast("Locked Teams E2E vault");
                            cx.notify();
                        })),
                )
                .child(
                    primary_cta_button("trust-teams-sync", "Sync Vault", tokens).on_click(
                        cx.listener(|this, _ev, _window, cx| {
                            this.core.trust.trigger_teams_sync();
                            this.push_toast("Triggered Teams E2E vault sync");
                            cx.notify();
                        }),
                    ),
                ),
        );
    } else {
        card = card.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .child(
                    ghost_button(
                        "trust-teams-refresh",
                        "Refresh",
                        tokens.text_secondary,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.core.trust.refresh_teams_status();
                        cx.notify();
                    })),
                ),
        );
    }

    card.into_any_element()
}

fn render_pending_devices_card(
    teams: &TeamsVaultSnapshot,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mut list = div()
        .id("trust-teams-pending-scroll")
        .flex()
        .flex_col()
        .max_h(px(220.0))
        .gap(px(7.0))
        .overflow_y_scroll();

    for (idx, dev) in teams.pending_devices.iter().enumerate() {
        let device_id = dev.device_id;
        list = list.child(
            div()
                .id(("trust-teams-device-row", idx))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(11.0))
                .py(px(9.0))
                .gap(px(10.0))
                .rounded(px(8.0))
                .bg(tokens.bg_base)
                .border_1()
                .border_color(tokens.tint(tokens.ai_amber, 0.28))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .min_w_0()
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_primary)
                                .truncate()
                                .child(dev.label.clone()),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.0))
                                .text_color(tokens.text_muted)
                                .truncate()
                                .child(format!("{} · {}", dev.fingerprint, dev.requested_at)),
                        ),
                )
                .child(
                    tinted_button(
                        ("trust-teams-approve-dev", idx),
                        "Approve",
                        tokens.status_ok,
                        tokens,
                    )
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.core.trust.approve_pending_device(device_id);
                        this.push_toast("Approving pending team device");
                        cx.notify();
                    })),
                ),
        );
    }

    sculpted_card(tokens)
        .flex()
        .flex_col()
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
                .child(section_eyebrow("PENDING DEVICE APPROVALS", tokens))
                .child(pill_chip(
                    format!("{} pending", teams.pending_devices.len()),
                    tokens.ai_amber,
                    tokens,
                )),
        )
        .child(div().p(px(14.0)).child(list))
        .into_any_element()
}

fn render_audit_chain_card(
    teams: &TeamsVaultSnapshot,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let (badge_label, badge_color) = match teams.audit_chain_valid {
        Some(true) => ("Chain Verified", tokens.status_ok),
        Some(false) => ("Integrity Alert", tokens.status_err),
        None => ("Unverified", tokens.text_muted),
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
                        .child(icon("shield", 14.0, badge_color))
                        .child(section_eyebrow("HASH-CHAINED AUDIT", tokens)),
                )
                .child(pill_chip(badge_label, badge_color, tokens)),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(tokens.bg_base)
                .border_1()
                .border_color(tokens.border_subtle)
                .child(status_dot(badge_color, 5.5))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .min_w_0()
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tokens.text_primary)
                                .child(format!(
                                    "{} signed audit entries",
                                    teams.audit_chain_entries
                                )),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.5))
                                .text_color(tokens.text_secondary)
                                .child(teams.audit_chain_detail.clone()),
                        ),
                ),
        )
        .child(
            div().flex().flex_row().items_center().justify_end().child(
                tinted_button(
                    "trust-audit-verify",
                    "Verify Chain",
                    tokens.accent_sage,
                    tokens,
                )
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.core.trust.verify_audit_chain();
                    this.push_toast("Verifying Ed25519 + ML-DSA audit hash chain");
                    cx.notify();
                })),
            ),
        )
        .into_any_element()
}

fn kv_row(
    label: &'static str,
    value: String,
    value_color: gpui::Rgba,
    tokens: &PaletteTokens,
) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(10.5))
                .text_color(tokens.text_muted)
                .child(label),
        )
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(value_color)
                .truncate()
                .child(value),
        )
        .into_any_element()
}
