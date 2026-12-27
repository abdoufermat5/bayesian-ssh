//! AI Jail Human Approval Gate (`WorkspaceMode::AiJail`).
//!
//! Styled in Cockpit-Amber (`#C2995E`) with honest empty state when no proposals are queued:
//! - Pending proposal queue from `ws.core.ai_proposals`
//! - Proposed command card + real unified diff preview (zero fabricated diffs)
//! - `Approve` / `Deny` actions wired to `core.approve_ai_proposal(id, true/false)`

use gpui::{AnyElement, Context, FontWeight, Rgba, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    pill_chip, primary_cta_button, risk_badge, sculpted_card, section_eyebrow, tinted_button,
};
use crate::components::resize_handle::{ResizeTarget, col_resize_handle};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, hex_alpha, icon};

/// Renders the Cockpit-Amber AI Jail Human Approval Gate stage.
pub fn render_ai_jail(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let proposals = &ws.core.ai_proposals;
    let pending_count = proposals.iter().filter(|p| p.approved.is_none()).count();

    let banner = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(16.0))
        .py(px(11.0))
        .rounded(px(12.0))
        .bg(hex_alpha(0xC2995E, 0.10))
        .border_1()
        .border_color(tokens.tint(tokens.ai_amber, 0.38))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(8.0))
                        .bg(tokens.tint(tokens.ai_amber, 0.16))
                        .border_1()
                        .border_color(tokens.tint(tokens.ai_amber, 0.34))
                        .child(icon("sparkles", 14.0, tokens.ai_amber)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(1.5))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.ai_amber)
                                .child("AI JAIL · HUMAN APPROVAL GATE"),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(tokens.text_secondary)
                                .child(
                                    "Every agent-proposed remote mutation requires explicit signed human approval.",
                                ),
                        ),
                ),
        )
        .child(pill_chip(
            if pending_count == 0 {
                "Gate idle".to_string()
            } else {
                format!("{pending_count} pending")
            },
            if pending_count == 0 {
                tokens.status_ok
            } else {
                tokens.ai_amber
            },
            tokens,
        ));

    if proposals.is_empty() {
        return div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(16.0))
            .py(px(8.0))
            .gap(px(12.0))
            .child(banner)
            .child(render_idle_gate(tokens))
            .into_any_element();
    }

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
        let hover_wash = tokens.hover_wash();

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
                    tokens.tint(tokens.bg_base, 0.48)
                })
                .border_1()
                .border_color(if is_selected {
                    tokens.ai_amber
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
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
        render_idle_gate(tokens)
    };

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(16.0))
        .py(px(8.0))
        .gap(px(12.0))
        .child(banner)
        .child(
            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_h_0()
                .child(
                    sculpted_card(tokens)
                        .flex()
                        .flex_col()
                        .w(px(ws.clamp_panel_width(
                            ws.splits.ai_queue_width,
                            220.0,
                            380.0,
                        )))
                        .flex_shrink_0()
                        .min_h_0()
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
                                .child(section_eyebrow("PROPOSAL QUEUE", tokens))
                                .child(pill_chip(
                                    format!("{}", proposals.len()),
                                    tokens.text_secondary,
                                    tokens,
                                )),
                        )
                        .child(queue_list),
                )
                .child(col_resize_handle(
                    "ai-queue-col-resize",
                    ResizeTarget::AiQueueCol,
                    ws,
                    tokens,
                    cx,
                ))
                .child(detail),
        )
        .into_any_element()
}

fn render_idle_gate(tokens: &PaletteTokens) -> AnyElement {
    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .p(px(32.0))
        .gap(px(14.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .w(px(48.0))
                .h(px(48.0))
                .rounded(px(14.0))
                .bg(tokens.tint(tokens.ai_amber, 0.12))
                .border_1()
                .border_color(tokens.tint(tokens.ai_amber, 0.32))
                .child(icon("shield", 22.0, tokens.ai_amber)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child("Approval Gate Idle — No pending AI commands"),
                )
                .child(
                    div()
                        .max_w(px(480.0))
                        .text_size(px(12.0))
                        .text_color(tokens.text_secondary)
                        .child(
                            "Connect an MCP client or start the bssh AI Jail daemon to review, inspect diffs, and sign agent-requested commands before execution.",
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .px(px(14.0))
                .py(px(9.0))
                .rounded(px(9.0))
                .bg(tokens.bg_base)
                .border_1()
                .border_color(tokens.border_subtle)
                .child(icon("terminal", 13.0, tokens.accent_sage))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.5))
                        .text_color(tokens.text_primary)
                        .child("bssh ai serve"),
                ),
        )
        .into_any_element()
}

fn render_proposal_detail(
    prop: &bssh_gui_core::app_core::AiProposalItem,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let prop_id = prop.id;
    let has_diff = !prop.diff_preview.trim().is_empty();

    let diff_section = if has_diff {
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

        for line in prop.diff_preview.lines() {
            let (fg, bg): (Rgba, Option<Rgba>) =
                if line.starts_with('+') && !line.starts_with("+++") {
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
                .child(line.to_string());
            if let Some(bg_col) = bg {
                row = row.bg(bg_col);
            }
            diff_box = diff_box.child(row);
        }
        diff_box.into_any_element()
    } else {
        div()
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(9.0))
            .bg(tokens.bg_base)
            .border_1()
            .border_color(tokens.border_subtle)
            .text_size(px(11.5))
            .text_color(tokens.text_muted)
            .child("No file diff attached to this command proposal.")
            .into_any_element()
    };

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
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_primary)
                                .truncate()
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
                        .flex_shrink_0()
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
                        .child(diff_section),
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
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .child(icon("shield", 13.0, tokens.text_muted))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(tokens.text_muted)
                                .child(match prop.approved {
                                    None => "Decision recorded to local audit trail on confirm",
                                    Some(true) => "Decision: Approved and logged",
                                    Some(false) => {
                                        "Decision: Denied · execution blocked by AI Jail"
                                    }
                                }),
                        ),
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
