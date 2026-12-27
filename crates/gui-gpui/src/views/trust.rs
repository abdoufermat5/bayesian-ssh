//! Trust, PQC Readiness & Local SSH Key Inventory view (`WorkspaceMode::Trust`).
//!
//! 100% real data:
//! - Real PQC Readiness KPI from `ws.core.pqc_summary`
//! - Real local SSH public keys discovered via `ws.core.list_local_ssh_keys()` (`~/.ssh/*.pub`)
//! - Real PQC Remediation Queue from `ws.core.pqc_summary.remediation_targets`
//! - Clean OIDC Ephemeral SSH CA & Teams E2E Audit overview cards (zero fabricated audit hashes)

use bssh_gui_core::events::PqcBadge;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px, relative};

use crate::app::BsshWorkspace;
use crate::components::badges::{pill_chip, pqc_badge, sculpted_card, section_eyebrow, status_dot};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

/// Renders the Trust, PQC Readiness, Local SSH Keys, and CA/E2E overview stage.
pub fn render_trust(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    _cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let summary = &ws.core.pqc_summary;
    let total_hosts = summary.total_hosts;
    let pq_hosts = summary.pq_hosts;
    let classical_hosts = summary.classical_hosts;
    let pct = summary.readiness_percent.clamp(0.0, 100.0);
    let local_keys = ws.core.list_local_ssh_keys();
    let pq_badge = PqcBadge::PostQuantum {
        algorithm: "mlkem768x25519-sha256".to_string(),
    };

    div()
        .id("trust-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(16.0))
        .py(px(8.0))
        .gap(px(12.0))
        .overflow_y_scroll()
        .child(
            // Upper row: Real PQC Readiness KPI + Real Local SSH Keys inventory
            div()
                .flex()
                .flex_row()
                .w_full()
                .gap(px(12.0))
                .child(render_pqc_readiness_card(
                    total_hosts,
                    pq_hosts,
                    classical_hosts,
                    pct,
                    &pq_badge,
                    tokens,
                ))
                .child(render_local_ssh_keys_card(&local_keys, tokens)),
        )
        .child(
            // Lower row: Real PQC Remediation Queue + OIDC CA / Teams E2E Audit overview
            div()
                .flex()
                .flex_row()
                .w_full()
                .gap(px(12.0))
                .child(render_remediation_queue(
                    total_hosts,
                    &summary.remediation_targets,
                    tokens,
                ))
                .child(render_trust_architecture_cards(tokens)),
        )
        .into_any_element()
}

fn render_pqc_readiness_card(
    total_hosts: usize,
    pq_hosts: usize,
    classical_hosts: usize,
    pct: f32,
    pq_badge: &PqcBadge,
    tokens: &PaletteTokens,
) -> AnyElement {
    let has_hosts = total_hosts > 0;
    let kpi_color = if !has_hosts {
        tokens.text_muted
    } else if pct >= 80.0 {
        tokens.status_ok
    } else if pct >= 40.0 {
        tokens.ai_amber
    } else {
        tokens.status_err
    };

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .p(px(16.0))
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
                        .child(icon("shield", 14.0, kpi_color))
                        .child(section_eyebrow("POST-QUANTUM READINESS", tokens)),
                )
                .child(pqc_badge(pq_badge, tokens)),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(14.0))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(34.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(kpi_color)
                        .child(if has_hosts {
                            format!("{pct:.0}%")
                        } else {
                            "—".to_string()
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_primary)
                                .child(if has_hosts {
                                    format!("{pq_hosts} / {total_hosts} hosts hybrid PQ-hardened")
                                } else {
                                    "No hosts scanned yet".to_string()
                                }),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.5))
                                .text_color(tokens.text_muted)
                                .child(if has_hosts {
                                    format!(
                                        "mlkem768x25519-sha256 · {classical_hosts} classical · {} unprobed",
                                        total_hosts
                                            .saturating_sub(pq_hosts)
                                            .saturating_sub(classical_hosts)
                                    )
                                } else {
                                    "Run `bssh audit --pqc` after adding hosts".to_string()
                                }),
                        ),
                ),
        )
        .child(
            div()
                .w_full()
                .h(px(6.0))
                .rounded_full()
                .bg(tokens.tint(tokens.text_primary, 0.08))
                .child(
                    div()
                        .h_full()
                        .w(relative(if has_hosts {
                            (pct / 100.0).max(0.02)
                        } else {
                            0.0
                        }))
                        .rounded_full()
                        .bg(kpi_color),
                ),
        )
        .into_any_element()
}

fn render_local_ssh_keys_card(
    local_keys: &[(String, String)],
    tokens: &PaletteTokens,
) -> AnyElement {
    let mut list = div()
        .id("trust-local-keys-scroll")
        .flex()
        .flex_col()
        .max_h(px(176.0))
        .gap(px(6.0))
        .overflow_y_scroll();

    if local_keys.is_empty() {
        list = list.child(
            div()
                .flex()
                .flex_col()
                .p(px(12.0))
                .gap(px(4.0))
                .rounded(px(9.0))
                .bg(tokens.tint(tokens.bg_base, 0.48))
                .border_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_secondary)
                        .child("No public keys found in ~/.ssh/*.pub"),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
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
                    .py(px(7.0))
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

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .p(px(16.0))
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
                        .child(icon("key", 14.0, tokens.accent_sage))
                        .child(section_eyebrow("LOCAL SSH KEYS · ~/.ssh/*.pub", tokens)),
                )
                .child(pill_chip(
                    format!("{} found", local_keys.len()),
                    if local_keys.is_empty() {
                        tokens.text_muted
                    } else {
                        tokens.accent_sage
                    },
                    tokens,
                )),
        )
        .child(list)
        .into_any_element()
}

fn render_remediation_queue(
    total_hosts: usize,
    targets: &[String],
    tokens: &PaletteTokens,
) -> AnyElement {
    let body = if total_hosts == 0 {
        div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .py(px(28.0))
            .gap(px(8.0))
            .child(icon("shield", 20.0, tokens.text_muted))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens.text_primary)
                    .child("Add hosts and run bssh audit --pqc"),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(tokens.text_muted)
                    .child("Hosts without hybrid ML-KEM-768 KEX will appear here for remediation."),
            )
            .into_any_element()
    } else if targets.is_empty() {
        div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .py(px(28.0))
            .gap(px(8.0))
            .child(icon("check", 20.0, tokens.status_ok))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens.status_ok)
                    .child("All tracked hosts are PQC-ready"),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(tokens.text_muted)
                    .child("Every saved connection in your inventory has negotiated hybrid PQC."),
            )
            .into_any_element()
    } else {
        let mut list = div()
            .id("trust-remediation-scroll")
            .flex()
            .flex_col()
            .max_h(px(240.0))
            .gap(px(7.0))
            .overflow_y_scroll();

        for host in targets {
            list = list.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(11.0))
                    .py(px(9.0))
                    .gap(px(10.0))
                    .rounded(px(9.0))
                    .bg(tokens.tint(tokens.bg_base, 0.50))
                    .border_1()
                    .border_color(tokens.tint(tokens.ai_amber, 0.28))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .min_w_0()
                            .child(status_dot(tokens.ai_amber, 5.5))
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(tokens.text_primary)
                                    .truncate()
                                    .child(host.clone()),
                            ),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(10.0))
                            .text_color(tokens.ai_amber)
                            .whitespace_nowrap()
                            .child("bssh audit --pqc"),
                    ),
            );
        }
        list.into_any_element()
    };

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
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
                .child(section_eyebrow("PQC REMEDIATION QUEUE", tokens))
                .child(pill_chip(
                    if targets.is_empty() {
                        "0 pending".to_string()
                    } else {
                        format!("{} host(s)", targets.len())
                    },
                    if targets.is_empty() {
                        tokens.status_ok
                    } else {
                        tokens.ai_amber
                    },
                    tokens,
                )),
        )
        .child(div().p(px(14.0)).child(body))
        .into_any_element()
}

fn render_trust_architecture_cards(tokens: &PaletteTokens) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(12.0))
        .child(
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
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(icon("shield", 14.0, tokens.accent_steel))
                                .child(section_eyebrow("OIDC EPHEMERAL SSH CA", tokens)),
                        )
                        .child(pill_chip("Short-lived certs", tokens.accent_steel, tokens)),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(tokens.text_secondary)
                        .child(
                            "Replace static SSH keys with short-lived FIDO2 / OIDC user certificates minted on demand via your configured identity provider.",
                        ),
                )
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(8.0))
                        .bg(tokens.bg_base)
                        .border_1()
                        .border_color(tokens.border_subtle)
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child("bssh ca sign --ttl 4h"),
                ),
        )
        .child(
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
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(icon("lock", 14.0, tokens.accent_sage))
                                .child(section_eyebrow("TEAMS E2E VAULT & AUDIT", tokens)),
                        )
                        .child(pill_chip("Zero-knowledge", tokens.accent_sage, tokens)),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(tokens.text_secondary)
                        .child(
                            "Sync team hosts, snippets, and signed Ed25519 + ML-DSA-65 audit chains end-to-end encrypted without exposing plaintext secrets to relays.",
                        ),
                )
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(8.0))
                        .bg(tokens.bg_base)
                        .border_1()
                        .border_color(tokens.border_subtle)
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child("bssh teams sync --verify"),
                ),
        )
        .into_any_element()
}
