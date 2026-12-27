//! Teams E2E Vault status & Hash-Chained Audit verification cards.

use bssh_gui_core::trust_live::TeamsVaultSnapshot;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, primary_cta_button, sculpted_card, section_eyebrow, status_dot,
    tinted_button,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

/// Renders the Teams E2E Vault sync card and Hash-Chained Audit verification card.
pub(super) fn render_teams_panel(
    teams: &TeamsVaultSnapshot,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(12.0))
        .child(render_teams_vault_card(teams, tokens, cx))
        .child(render_audit_chain_card(teams, tokens, cx))
        .into_any_element()
}

fn render_teams_vault_card(
    teams: &TeamsVaultSnapshot,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let vault_badge = if teams.configured {
        pill_chip("Zero-knowledge · Linked", tokens.accent_sage, tokens)
    } else {
        pill_chip("Not configured", tokens.text_muted, tokens)
    };

    let sync_btn = if teams.configured {
        primary_cta_button("trust-teams-sync", "Sync Vault", tokens)
    } else {
        tinted_button("trust-teams-sync", "Sync Vault", tokens.accent_sage, tokens)
    }
    .on_click(cx.listener(|this, _ev, _window, cx| {
        this.core.trust.trigger_teams_sync();
        this.push_toast("Triggered Teams E2E vault sync");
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
                        .child(icon("lock", 14.0, tokens.accent_sage))
                        .child(section_eyebrow("TEAMS E2E VAULT", tokens)),
                )
                .child(vault_badge),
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
                .child(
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
                                .child("TEAM"),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tokens.text_primary)
                                .truncate()
                                .child(teams.team_name.clone().unwrap_or_else(|| "—".to_string())),
                        ),
                )
                .child(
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
                                .child("RELAY"),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.5))
                                .text_color(tokens.text_secondary)
                                .truncate()
                                .child(
                                    teams
                                        .server_url
                                        .clone()
                                        .unwrap_or_else(|| "Not linked".to_string()),
                                ),
                        ),
                )
                .child(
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
                                .child("SYNC"),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.5))
                                .text_color(tokens.text_secondary)
                                .truncate()
                                .child(teams.last_sync_status.clone()),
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
                .child(sync_btn),
        )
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
