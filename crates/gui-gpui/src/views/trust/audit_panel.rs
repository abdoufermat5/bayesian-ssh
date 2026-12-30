//! Security Audit KPI score/grade card, permission fixer, and severity-ranked findings list.

use std::sync::Arc;

use bssh_gui_core::trust_live::SecurityAuditSnapshot;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px, relative, uniform_list};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    pill_chip, primary_cta_button, sculpted_card, section_eyebrow, tinted_button,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

/// Renders the Security Audit tab inside the Trust Workbench.
pub(super) fn render_audit_panel(
    audit: &SecurityAuditSnapshot,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let score_color = if !audit.ran {
        tokens.text_muted
    } else if audit.score >= 80 {
        tokens.status_ok
    } else if audit.score >= 50 {
        tokens.ai_amber
    } else {
        tokens.status_err
    };

    let header_card = sculpted_card(tokens)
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
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.0))
                        .min_w_0()
                        .child(icon("shield", 14.0, score_color))
                        .child(section_eyebrow("SECURITY AUDIT", tokens))
                        .when_some(audit.last_run_at.clone(), |el, ts| {
                            el.child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.0))
                                    .text_color(tokens.text_muted)
                                    .min_w_0()
                                    .child(format!("Last run: {ts}")),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.0))
                        .flex_shrink_0()
                        .child(
                            tinted_button(
                                "trust-audit-fix-perms",
                                "Fix Permissions (0600)",
                                tokens.accent_sage,
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, _window, cx| {
                                    this.core.fix_ssh_key_permissions();
                                    this.push_toast(
                                        "Tightening SSH private key permissions to 0600",
                                    );
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            primary_cta_button("trust-audit-run", "Run Security Audit", tokens)
                                .on_click(cx.listener(|this, _ev, _window, cx| {
                                    this.core.run_security_audit();
                                    this.push_toast("Running local SSH security audit");
                                    cx.notify();
                                })),
                        ),
                ),
        )
        .when(audit.ran, |card| {
            let pct = (audit.score.clamp(0, 100) as f32) / 100.0;
            card.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(14.0))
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
                                    .text_color(score_color)
                                    .flex_shrink_0()
                                    .child(format!("{}", audit.score)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(8.0))
                                            .min_w_0()
                                            .child(
                                                pill_chip(
                                                    format!("Grade {}", audit.grade),
                                                    score_color,
                                                    tokens,
                                                )
                                                .flex_shrink_0(),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(13.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(tokens.text_primary)
                                                    .min_w_0()
                                                    .child(audit.rating.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_size(px(10.5))
                                            .text_color(tokens.text_muted)
                                            .child(format!(
                                                "{} total finding(s)",
                                                audit.findings.len()
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.0))
                            .flex_shrink_0()
                            .child(pill_chip(
                                format!("{} critical", audit.critical),
                                tokens.status_err,
                                tokens,
                            ))
                            .child(pill_chip(
                                format!("{} warning", audit.warning),
                                tokens.ai_amber,
                                tokens,
                            ))
                            .child(pill_chip(
                                format!("{} info", audit.info),
                                tokens.accent_steel,
                                tokens,
                            )),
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
                            .w(relative(pct.max(0.02)))
                            .rounded_full()
                            .bg(score_color),
                    ),
            )
        });

    let findings_body = if !audit.ran {
        div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .py(px(32.0))
            .gap(px(8.0))
            .child(icon("shield", 22.0, tokens.text_muted))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens.text_primary)
                    .child("Audit has not been run yet"),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(tokens.text_muted)
                    .text_center()
                    .child("Click Run Security Audit to inspect SSH key permissions, config hygiene, and host-key checks."),
            )
            .into_any_element()
    } else if audit.findings.is_empty() {
        div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .py(px(28.0))
            .gap(px(8.0))
            .child(icon("check", 22.0, tokens.status_ok))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens.status_ok)
                    .child("No security findings detected"),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(tokens.text_muted)
                    .text_center()
                    .child("Your local SSH configuration and key permissions passed all checks."),
            )
            .into_any_element()
    } else {
        let findings = Arc::new(audit.findings.clone());
        let count = findings.len();
        let list_h = (count as f32 * 110.0).min(460.0);
        let tokens_copy = *tokens;
        uniform_list(
            "trust-audit-findings-list",
            count,
            cx.processor(move |_ws, range: std::ops::Range<usize>, _window, _cx| {
                let mut out = Vec::with_capacity(range.len());
                for idx in range {
                    let Some(finding) = findings.get(idx) else {
                        continue;
                    };
                    let sev_lower = finding.severity.to_ascii_lowercase();
                    let (sev_label, sev_color) =
                        if sev_lower.contains("crit") || sev_lower.contains("err") {
                            ("CRITICAL", tokens_copy.status_err)
                        } else if sev_lower.contains("warn") {
                            ("WARNING", tokens_copy.ai_amber)
                        } else {
                            ("INFO", tokens_copy.accent_steel)
                        };

                    out.push(
                        div().h(px(110.0)).pb(px(8.0)).w_full().child(
                            div()
                                .id(("trust-audit-finding", idx))
                                .flex()
                                .flex_col()
                                .h_full()
                                .w_full()
                                .min_w_0()
                                .p(px(11.0))
                                .gap(px(5.0))
                                .rounded(px(9.0))
                                .overflow_hidden()
                                .bg(tokens_copy.tint(tokens_copy.bg_base, 0.52))
                                .border_1()
                                .border_color(tokens_copy.tint(sev_color, 0.28))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(8.0))
                                        .child(
                                            pill_chip(sev_label, sev_color, &tokens_copy)
                                                .flex_shrink_0(),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(tokens_copy.text_primary)
                                                .truncate()
                                                .child(finding.title.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_size(px(11.0))
                                        .text_color(tokens_copy.text_secondary)
                                        .truncate()
                                        .child(finding.description.clone()),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(6.0))
                                        .px(px(9.0))
                                        .py(px(5.0))
                                        .rounded(px(6.0))
                                        .bg(tokens_copy.bg_base)
                                        .border_1()
                                        .border_color(tokens_copy.border_subtle)
                                        .child(div().flex_shrink_0().child(icon(
                                            "check",
                                            11.5,
                                            tokens_copy.accent_sage,
                                        )))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .font_family(FONT_MONO)
                                                .text_size(px(10.5))
                                                .text_color(tokens_copy.accent_sage)
                                                .truncate()
                                                .child(finding.remediation.clone()),
                                        ),
                                ),
                        ),
                    );
                }
                out
            }),
        )
        .h(px(list_h))
        .w_full()
        .into_any_element()
    };

    let findings_card = sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .px(px(14.0))
                .py(px(10.0))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .child(section_eyebrow("AUDIT FINDINGS", tokens))
                .child(
                    pill_chip(
                        format!("{}", audit.findings.len()),
                        if audit.critical > 0 {
                            tokens.status_err
                        } else if audit.warning > 0 {
                            tokens.ai_amber
                        } else {
                            tokens.text_secondary
                        },
                        tokens,
                    )
                    .flex_shrink_0(),
                ),
        )
        .child(div().w_full().p(px(14.0)).child(findings_body));

    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .gap(px(12.0))
        .child(header_card)
        .child(findings_card)
        .into_any_element()
}
