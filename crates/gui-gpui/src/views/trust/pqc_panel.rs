//! Post-Quantum Readiness KPI, live fleet handshake scanner, and remediation queue panel.

use bssh_gui_core::events::PqcBadge;
use bssh_gui_core::trust_live::PqcScanProgress;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px, relative};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, pqc_badge, primary_cta_button, sculpted_card, section_eyebrow,
    status_dot, tinted_button,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

/// Renders the PQC Readiness KPI card with a live `"Scan Fleet PQC"` CTA and progress bar.
pub(super) fn render_pqc_readiness_card(
    ws: &BsshWorkspace,
    scan: &PqcScanProgress,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let summary = &ws.core.pqc_summary;
    let total_hosts = summary.total_hosts;
    let pq_hosts = summary.pq_hosts;
    let classical_hosts = summary.classical_hosts;
    let pct = summary.readiness_percent.clamp(0.0, 100.0);
    let has_hosts = total_hosts > 0;

    let pq_badge = PqcBadge::PostQuantum {
        algorithm: "mlkem768x25519-sha256".to_string(),
    };

    let kpi_color = if !has_hosts {
        tokens.text_muted
    } else if pct >= 80.0 {
        tokens.status_ok
    } else if pct >= 40.0 {
        tokens.ai_amber
    } else {
        tokens.status_err
    };

    let scan_fraction = if scan.total > 0 {
        (scan.completed as f32 / scan.total as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let scan_action = if scan.running {
        tinted_button(
            "trust-pqc-scan-running",
            format!("Scanning {}/{}…", scan.completed, scan.total),
            tokens.accent_steel,
            tokens,
        )
    } else {
        primary_cta_button("trust-pqc-scan-btn", "Scan Fleet PQC", tokens).on_click(cx.listener(
            |this, _ev, _window, cx| {
                this.core.trigger_pqc_fleet_scan();
                this.push_toast("Started live PQC handshake scan across fleet");
                cx.notify();
            },
        ))
    };

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .p(px(16.0))
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .min_w_0()
                        .child(icon("shield", 14.0, kpi_color))
                        .child(section_eyebrow("POST-QUANTUM READINESS", tokens)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .flex_shrink_0()
                        .child(pqc_badge(&pq_badge, tokens))
                        .child(scan_action),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(14.0))
                .min_w_0()
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(34.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(kpi_color)
                        .flex_shrink_0()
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
                        .flex_1()
                        .gap(px(3.0))
                        .min_w_0()
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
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
                                .w_full()
                                .min_w_0()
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
                                    "Add hosts in Fleet and click Scan Fleet PQC".to_string()
                                }),
                        ),
                ),
        )
        .child(
            div()
                .w_full()
                .h(px(6.0))
                .overflow_hidden()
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
        .when(
            scan.running || scan.total > 0 || scan.last_completed_at.is_some(),
            |el| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_shrink_0()
                        .w_full()
                        .p(px(10.0))
                        .gap(px(6.0))
                        .rounded(px(8.0))
                        .bg(tokens.tint(tokens.bg_base, 0.52))
                        .border_1()
                        .border_color(tokens.border_subtle)
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(10.5))
                                        .text_color(tokens.text_secondary)
                                        .min_w_0()
                                        .child(if scan.running {
                                            format!(
                                                "Probing SSH KEX handshakes ({}/{})",
                                                scan.completed, scan.total
                                            )
                                        } else {
                                            format!(
                                                "Last scan: {}/{} hosts probed",
                                                scan.completed, scan.total
                                            )
                                        }),
                                )
                                .when_some(scan.last_completed_at.clone(), |row, ts| {
                                    row.child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_size(px(10.0))
                                            .text_color(tokens.text_muted)
                                            .flex_shrink_0()
                                            .child(ts),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(4.0))
                                .overflow_hidden()
                                .rounded_full()
                                .bg(tokens.tint(tokens.text_primary, 0.08))
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(if scan_fraction > 0.0 {
                                            scan_fraction.max(0.02)
                                        } else {
                                            0.0
                                        }))
                                        .rounded_full()
                                        .bg(if scan.running {
                                            tokens.accent_steel
                                        } else {
                                            tokens.status_ok
                                        }),
                                ),
                        ),
                )
            },
        )
        .when_some(scan.last_error.clone(), |el, err_msg| {
            el.child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .w_full()
                    .gap(px(7.0))
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .bg(tokens.tint(tokens.status_err, 0.10))
                    .border_1()
                    .border_color(tokens.tint(tokens.status_err, 0.30))
                    .child(div().flex_shrink_0().mt(px(2.0)).child(icon(
                        "alert",
                        13.0,
                        tokens.status_err,
                    )))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(FONT_MONO)
                            .text_size(px(10.5))
                            .text_color(tokens.status_err)
                            .child(err_msg),
                    ),
            )
        })
        .into_any_element()
}

/// Renders the PQC Remediation Queue card listing hosts requiring hybrid ML-KEM-768 upgrade.
pub(super) fn render_remediation_queue(
    ws: &BsshWorkspace,
    scan: &PqcScanProgress,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let summary = &ws.core.pqc_summary;
    let total_hosts = summary.total_hosts;
    let targets = &summary.remediation_targets;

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
                    .child("Add hosts and run Scan Fleet PQC"),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(tokens.text_muted)
                    .text_center()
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
                    .text_center()
                    .child("Every saved connection in your inventory has negotiated hybrid PQC."),
            )
            .into_any_element()
    } else {
        let mut list = div().flex().flex_col().w_full().gap(px(7.0));

        for (idx, host) in targets.iter().enumerate() {
            list = list.child(
                div()
                    .id(("trust-remediation-row", idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .flex_shrink_0()
                    .w_full()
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
                            .flex_1()
                            .gap(px(8.0))
                            .min_w_0()
                            .child(status_dot(tokens.ai_amber, 5.5))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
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
                            .flex_shrink_0()
                            .font_family(FONT_MONO)
                            .text_size(px(10.0))
                            .text_color(tokens.ai_amber)
                            .whitespace_nowrap()
                            .child("Upgrade OpenSSH ≥ 9.9"),
                    ),
            );
        }
        list.into_any_element()
    };

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .px(px(14.0))
                .py(px(10.0))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .child(section_eyebrow("PQC REMEDIATION QUEUE", tokens))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .flex_shrink_0()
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
                        ))
                        .when(!scan.running && total_hosts > 0, |el| {
                            el.child(
                                ghost_button(
                                    "trust-remediation-rescan",
                                    "Re-scan",
                                    tokens.text_secondary,
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    |this, _ev, _window, cx| {
                                        this.core.trigger_pqc_fleet_scan();
                                        cx.notify();
                                    },
                                )),
                            )
                        }),
                ),
        )
        .child(div().w_full().p(px(14.0)).child(body))
        .into_any_element()
}
