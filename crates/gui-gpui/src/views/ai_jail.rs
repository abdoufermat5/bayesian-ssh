//! AI Jail Human Approval Gate (`WorkspaceMode::AiJail`, Penpot 06.A).
//!
//! Styled in Cockpit-Amber (`#C2995E`) showing:
//! - Pending proposal queue
//! - Proposed command in monospace card
//! - Risk badge & secret-redaction badge
//! - Unified diff preview
//! - `Approve` (Alabaster CTA) / `Deny` (Clay-Rose outline) buttons wired to
//!   `core.approve_ai_proposal(id, true/false)`.

use gpui::{AnyElement, Context, FontWeight, Rgba, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    pill_chip, primary_cta_button, risk_badge, sculpted_card, section_eyebrow, status_dot,
    tinted_button,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, hex_alpha};

/// Renders the Cockpit-Amber AI Jail Human Approval Gate stage.
pub fn render_ai_jail(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let proposals = &ws.core.ai_proposals;
    let selected_idx = ws.selected_ai_index.min(proposals.len().saturating_sub(1));
    let active_proposal = proposals.get(selected_idx);

    let mut queue_list = div()
        .id("ai-jail-queue-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(10.0))
        .gap(px(6.0))
        .overflow_y_scroll();

    for (idx, item) in proposals.iter().enumerate() {
        let is_selected = idx == selected_idx;
        let state_label = match item.approved {
            None => "AWAITING",
            Some(true) => "APPROVED",
            Some(false) => "DENIED",
        };
        let state_color = match item.approved {
            None => tokens.ai_amber,
            Some(true) => tokens.status_ok,
            Some(false) => tokens.status_err,
        };

        queue_list = queue_list.child(
            div()
                .id(("ai-proposal-row", idx))
                .flex()
                .flex_col()
                .p(px(10.0))
                .gap(px(5.0))
                .rounded(px(10.0))
                .bg(if is_selected {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.bg_base, 0.45)
                })
                .border_1()
                .border_color(if is_selected {
                    tokens.ai_amber
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.selected_ai_index = idx;
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(risk_badge(&item.risk_level, tokens))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(9.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(state_color)
                                .child(state_label),
                        ),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_primary)
                        .truncate()
                        .child(item.reason.clone()),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(tokens.text_muted)
                        .truncate()
                        .child(item.host.clone()),
                ),
        );
    }

    let detail = if let Some(prop) = active_proposal {
        render_proposal_detail(prop, tokens, cx)
    } else {
        sculpted_card(tokens)
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .text_size(px(12.5))
            .text_color(tokens.text_muted)
            .child("No AI proposals queued. Sandbox gate is idle.")
            .into_any_element()
    };

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(14.0))
        .py(px(6.0))
        .gap(px(10.0))
        .child(
            // Cockpit-Amber gate banner
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(14.0))
                .py(px(10.0))
                .rounded(px(12.0))
                .bg(hex_alpha(0xC2995E, 0.11))
                .border_1()
                .border_color(tokens.tint(tokens.ai_amber, 0.42))
                .flex_shrink_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(9.0))
                        .child(status_dot(tokens.ai_amber, 7.0))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.ai_amber)
                                .child("AI JAIL · HUMAN APPROVAL GATE"),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(tokens.text_secondary)
                                .child("No autonomous remote execution without explicit signed human consent."),
                        ),
                )
                .child(pill_chip(
                    format!(
                        "{} pending",
                        proposals.iter().filter(|p| p.approved.is_none()).count()
                    ),
                    tokens.ai_amber,
                    tokens,
                )),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_h_0()
                .gap(px(12.0))
                .child(
                    sculpted_card(tokens)
                        .flex()
                        .flex_col()
                        .w(px(300.0))
                        .flex_shrink_0()
                        .min_h_0()
                        .overflow_hidden()
                        .child(
                            div()
                                .px(px(14.0))
                                .py(px(10.0))
                                .border_b_1()
                                .border_color(tokens.border_subtle)
                                .child(section_eyebrow("PROPOSAL QUEUE", tokens)),
                        )
                        .child(queue_list),
                )
                .child(detail),
        )
        .into_any_element()
}

fn render_proposal_detail(
    prop: &bssh_gui_core::app_core::AiProposalItem,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let prop_id = prop.id;
    let diff_lines: Vec<String> = if prop.diff_preview.is_empty() {
        vec![
            "--- a/etc/postgresql/16/main/pg_hba.conf".to_string(),
            "+++ b/etc/postgresql/16/main/pg_hba.conf".to_string(),
            "@@ -92,2 +92,2 @@".to_string(),
            "-hostssl all analytics_ro 10.20.0.0/16 md5".to_string(),
            "+hostssl all analytics_ro 10.20.0.0/16 scram-sha-256".to_string(),
        ]
    } else {
        prop.diff_preview.lines().map(|l| l.to_string()).collect()
    };

    let mut diff_box = div()
        .id("ai-jail-diff-scroll")
        .flex()
        .flex_col()
        .w_full()
        .p(px(10.0))
        .gap(px(2.0))
        .rounded(px(9.0))
        .bg(tokens.bg_base)
        .border_1()
        .border_color(tokens.border_subtle)
        .font_family(FONT_MONO)
        .text_size(px(11.0))
        .overflow_y_scroll();

    for line in diff_lines {
        let (fg, bg): (Rgba, Option<Rgba>) = if line.starts_with('+') && !line.starts_with("+++") {
            (tokens.status_ok, Some(tokens.tint(tokens.status_ok, 0.10)))
        } else if line.starts_with('-') && !line.starts_with("---") {
            (
                tokens.status_err,
                Some(tokens.tint(tokens.status_err, 0.10)),
            )
        } else if line.starts_with("@@") {
            (tokens.accent_steel, None)
        } else {
            (tokens.text_secondary, None)
        };

        let mut row = div()
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(3.0))
            .text_color(fg)
            .whitespace_nowrap()
            .child(line);
        if let Some(bg_col) = bg {
            row = row.bg(bg_col);
        }
        diff_box = diff_box.child(row);
    }

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .border_color(tokens.tint(tokens.ai_amber, 0.36))
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(16.0))
                .py(px(12.0))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_primary)
                                .child(prop.reason.clone()),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.5))
                                .text_color(tokens.text_muted)
                                .child(format!("target: {}", prop.host)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(risk_badge(&prop.risk_level, tokens))
                        .child(pill_chip("Secrets Redacted", tokens.accent_sage, tokens)),
                ),
        )
        .child(
            div()
                .id("ai-jail-detail-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .p(px(16.0))
                .gap(px(12.0))
                .overflow_y_scroll()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .child(section_eyebrow("PROPOSED COMMAND", tokens))
                        .child(
                            div()
                                .px(px(12.0))
                                .py(px(10.0))
                                .rounded(px(9.0))
                                .bg(tokens.bg_base)
                                .border_1()
                                .border_color(tokens.tint(tokens.ai_amber, 0.34))
                                .font_family(FONT_MONO)
                                .text_size(px(11.5))
                                .text_color(tokens.text_primary)
                                .child(prop.command.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .child(section_eyebrow("UNIFIED DIFF PREVIEW", tokens))
                        .child(diff_box),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(16.0))
                .py(px(12.0))
                .bg(tokens.tint(tokens.bg_base, 0.50))
                .border_t_1()
                .border_color(tokens.border_subtle)
                .flex_shrink_0()
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(tokens.text_muted)
                        .child(match prop.approved {
                            None => "Signed Ed25519 audit entry recorded on decision",
                            Some(true) => "Decision: Approved and logged to hash-chain",
                            Some(false) => "Decision: Denied · execution blocked by AI Jail",
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            tinted_button("ai-deny-btn", "Deny", tokens.status_err, tokens)
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
                                    this.core.approve_ai_proposal(prop_id, false);
                                    this.push_toast("AI Jail: proposal denied & blocked");
                                    cx.notify();
                                })),
                        )
                        .child(
                            primary_cta_button("ai-approve-btn", "Approve", tokens).on_click(
                                cx.listener(move |this, _ev, _window, cx| {
                                    this.core.approve_ai_proposal(prop_id, true);
                                    this.push_toast("AI Jail: proposal approved & signed");
                                    cx.notify();
                                }),
                            ),
                        ),
                ),
        )
        .into_any_element()
}
