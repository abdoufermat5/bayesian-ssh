//! Trust & PQC Readiness view (`WorkspaceMode::Trust`, Penpot 05.A & 05.B).
//!
//! Displays:
//! - 94% PQC Readiness indicator card
//! - FIDO2 / OIDC Ephemeral SSH CA card
//! - PQC Remediation Queue
//! - Teams Zero-Knowledge E2E Vault + Ed25519 / ML-DSA-65 hash-chain log

use bssh_gui_core::events::PqcBadge;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px, relative};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    pill_chip, pqc_badge, primary_cta_button, sculpted_card, section_eyebrow, status_dot,
    tinted_button,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens};

/// Renders the Trust, PQC Readiness, Ephemeral CA, and E2E Vault stage.
pub fn render_trust(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let summary = &ws.core.pqc_summary;
    let pct = summary.readiness_percent.clamp(0.0, 100.0);
    let pqc_hosts = summary.pq_hosts;
    let total_hosts = summary.total_hosts.max(pqc_hosts);
    let classical_hosts = total_hosts.saturating_sub(pqc_hosts);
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
        .px(px(14.0))
        .py(px(6.0))
        .gap(px(12.0))
        .overflow_y_scroll()
        .child(
            // Upper KPI row: PQC Readiness + FIDO2 / OIDC Ephemeral CA
            div()
                .flex()
                .flex_row()
                .w_full()
                .gap(px(12.0))
                .child(
                    sculpted_card(tokens)
                        .flex()
                        .flex_col()
                        .flex_1()
                        .p(px(16.0))
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(section_eyebrow("POST-QUANTUM READINESS", tokens))
                                .child(pqc_badge(&pq_badge, tokens)),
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
                                        .text_size(px(36.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(tokens.status_ok)
                                        .child(format!("{pct:.0}%")),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(tokens.text_primary)
                                                .child(format!(
                                                    "{pqc_hosts} / {total_hosts} hosts hybrid PQ-hardened"
                                                )),
                                        )
                                        .child(
                                            div()
                                                .font_family(FONT_MONO)
                                                .text_size(px(10.5))
                                                .text_color(tokens.text_muted)
                                                .child(format!(
                                                    "mlkem768x25519-sha256 · {classical_hosts} classical pending"
                                                )),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(6.0))
                                .rounded_full()
                                .bg(tokens.tint(tokens.ai_amber, 0.24))
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(pct / 100.0))
                                        .rounded_full()
                                        .bg(tokens.status_ok),
                                ),
                        ),
                )
                .child(
                    sculpted_card(tokens)
                        .flex()
                        .flex_col()
                        .flex_1()
                        .p(px(16.0))
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(section_eyebrow("FIDO2 / OIDC EPHEMERAL SSH CA", tokens))
                                .child(pill_chip("TTL 03h 42m", tokens.accent_sage, tokens)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_primary)
                                        .child("Hardware-backed user certificate active"),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(10.5))
                                        .text_color(tokens.text_secondary)
                                        .child("issuer: oidc://idp.bayesian.internal · principal: sre-lead"),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(10.5))
                                        .text_color(tokens.text_muted)
                                        .child("sig: Ed25519 + ML-DSA-65 dual attestation verified"),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    primary_cta_button("ca-renew-btn", "Renew Ephemeral Cert", tokens)
                                        .on_click(cx.listener(|this, _ev, _window, cx| {
                                            this.push_toast(
                                                "FIDO2 touch verified · issued new 4h SSH CA certificate",
                                            );
                                            cx.notify();
                                        })),
                                )
                                .child(pill_chip("No static keys", tokens.status_ok, tokens)),
                        ),
                ),
        )
        .child(
            // Lower row: PQC Remediation Queue + Teams Zero-Knowledge E2E Vault Log
            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_h_0()
                .w_full()
                .gap(px(12.0))
                .child(render_remediation_queue(tokens, cx))
                .child(render_vault_hash_chain(tokens)),
        )
        .into_any_element()
}

fn render_remediation_queue(tokens: &PaletteTokens, cx: &mut Context<BsshWorkspace>) -> AnyElement {
    let items = [
        (
            "edge-legacy-01",
            "OpenSSH 8.9p1 · curve25519-sha256 only",
            "Upgrade to >= 9.9 or tunnel via bastion-eu-01 (PQ)",
        ),
        (
            "docker://redis-cache",
            "Internal socket · plaintext relay",
            "Wrap exec transport inside bssh-mux PQ session",
        ),
        (
            "legacy-ci-runner",
            "SSH-2.0-OpenSSH_8.4 · RSA host key",
            "Rotate to Ed25519 + enable ML-KEM-768 KEX wrapper",
        ),
    ];

    let cl_badge = PqcBadge::Classical {
        algorithm: "curve25519-sha256".to_string(),
    };
    let mut list = div().flex().flex_col().gap(px(8.0));
    for (idx, (host, issue, action)) in items.into_iter().enumerate() {
        list = list.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .p(px(11.0))
                .gap(px(10.0))
                .rounded(px(10.0))
                .bg(tokens.tint(tokens.bg_base, 0.50))
                .border_1()
                .border_color(tokens.tint(tokens.ai_amber, 0.28))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(7.0))
                                .child(pqc_badge(&cl_badge, tokens))
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_primary)
                                        .child(host),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(tokens.ai_amber)
                                .child(issue),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(tokens.text_muted)
                                .child(action),
                        ),
                )
                .child(
                    tinted_button(
                        ("remediate-host", idx),
                        "Harden",
                        tokens.accent_sage,
                        tokens,
                    )
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.push_toast(format!("Prepared PQ remediation plan for {host}"));
                        cx.notify();
                    })),
                ),
        );
    }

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
                .child(pill_chip("3 classical findings", tokens.ai_amber, tokens)),
        )
        .child(div().p(px(14.0)).child(list))
        .into_any_element()
}

fn render_vault_hash_chain(tokens: &PaletteTokens) -> AnyElement {
    let entries = [
        (
            "#408",
            "ed25519+mldsa65 · 9f2a..c41e",
            "Rotated bastion-eu-01 host cert",
            "2m ago",
        ),
        (
            "#407",
            "ed25519+mldsa65 · 3d18..b702",
            "Synced E2E vault envelope v14",
            "19m ago",
        ),
        (
            "#406",
            "ed25519+mldsa65 · 8c41..a93d",
            "Approved AI Jail diff #104",
            "41m ago",
        ),
        (
            "#405",
            "ed25519+mldsa65 · 1a77..e20f",
            "Signed replay cast-20261227-01",
            "1h ago",
        ),
    ];

    let mut rows = div().flex().flex_col().gap(px(7.0));
    for (seq, hash, msg, age) in entries {
        rows = rows.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(9.0))
                .bg(tokens.tint(tokens.bg_base, 0.48))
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
                        .child(status_dot(tokens.status_ok, 5.5))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(1.5))
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(tokens.text_primary)
                                        .truncate()
                                        .child(format!("{seq} · {msg}")),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(9.5))
                                        .text_color(tokens.text_muted)
                                        .child(hash),
                                ),
                        ),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(tokens.text_muted)
                        .whitespace_nowrap()
                        .child(age),
                ),
        );
    }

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
                .child(section_eyebrow(
                    "TEAMS ZERO-KNOWLEDGE VAULT & HASH-CHAIN",
                    tokens,
                ))
                .child(pill_chip("Chain Verified", tokens.status_ok, tokens)),
        )
        .child(div().p(px(14.0)).child(rows))
        .into_any_element()
}
