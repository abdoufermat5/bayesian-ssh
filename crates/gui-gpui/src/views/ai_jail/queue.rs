//! Tab 0 (`Live Gate & Runs`) approval queue, active time-boxed grants, and split layout.

use bssh_gui_core::ai_control::LiveAiSnapshot;
use bssh_gui_core::events::ToastLevel;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::detail::render_live_approval_detail;
use super::live::{render_connected_idle_detail, render_idle_gate, render_local_proposal_detail};
use super::live_sections::{render_handoffs_section, render_runs_section};
use crate::app::BsshWorkspace;
use crate::components::badges::{
    pill_chip, risk_badge, sculpted_card, section_eyebrow, tinted_button,
};
use crate::components::resize_handle::{ResizeTarget, col_resize_handle};
use crate::theme_bridge::{FONT_MONO, PaletteTokens};

pub(super) fn render_live_gate_tab(
    ws: &BsshWorkspace,
    snapshot: &LiveAiSnapshot,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let live_approvals = &snapshot.approvals;
    let local_proposals = &ws.core.ai_proposals;
    let has_any_queue = !live_approvals.is_empty()
        || !snapshot.runs.is_empty()
        || !snapshot.grants.is_empty()
        || !snapshot.handoffs.is_empty()
        || !snapshot.activity.is_empty()
        || !local_proposals.is_empty();

    if !has_any_queue {
        return render_idle_gate(ws, tokens, cx);
    }

    let hover_wash = tokens.hover_wash();
    let total_items = live_approvals.len() + local_proposals.len();
    let selected_idx = if total_items == 0 {
        0
    } else {
        ws.selected_ai_index.min(total_items - 1)
    };

    let mut left_scroll = div()
        .id("ai-live-left-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(10.0))
        .gap(px(10.0))
        .overflow_y_scroll();

    if !snapshot.runs.is_empty() {
        left_scroll = left_scroll.child(render_runs_section(snapshot, tokens, cx));
    }

    if !snapshot.handoffs.is_empty() {
        left_scroll = left_scroll.child(render_handoffs_section(snapshot, tokens, cx));
    }

    // 2. Pending Approval Queue (live Unix socket requests + any legacy local proposals)
    let mut queue_section = div().flex().flex_col().gap(px(6.0)).child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(section_eyebrow("APPROVAL QUEUE", tokens))
            .child(pill_chip(
                format!("{total_items}"),
                if total_items > 0 {
                    tokens.ai_amber
                } else {
                    tokens.text_muted
                },
                tokens,
            )),
    );

    if total_items == 0 {
        queue_section = queue_section.child(
            div()
                .p(px(10.0))
                .rounded(px(8.0))
                .bg(tokens.tint(tokens.bg_base, 0.45))
                .border_1()
                .border_color(tokens.border_subtle)
                .text_size(px(11.0))
                .text_color(tokens.text_muted)
                .child("No approvals waiting. Connected agents are running within policy."),
        );
    }

    for (idx, item) in live_approvals.iter().enumerate() {
        let is_selected = idx == selected_idx;
        queue_section = queue_section.child(
            div()
                .id(("ai-live-approval-row", idx))
                .flex()
                .flex_col()
                .p(px(10.0))
                .gap(px(4.5))
                .rounded(px(9.0))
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
                                .text_color(tokens.ai_amber)
                                .child(item.tier_label.clone()),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .truncate()
                        .child(item.title.clone()),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(tokens.text_muted)
                        .truncate()
                        .child(format!("{} · {}", item.host, item.client)),
                ),
        );
    }

    let offset = live_approvals.len();
    for (local_idx, item) in local_proposals.iter().enumerate() {
        let idx = offset + local_idx;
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
        queue_section = queue_section.child(
            div()
                .id(("ai-local-proposal-row", local_idx))
                .flex()
                .flex_col()
                .p(px(10.0))
                .gap(px(4.5))
                .rounded(px(9.0))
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

    left_scroll = left_scroll.child(queue_section);

    // 3. Active Time-Boxed Grants section
    if !snapshot.grants.is_empty() {
        let mut grants_section = div().flex().flex_col().gap(px(6.0)).child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(section_eyebrow("ACTIVE TIME-BOXED GRANTS", tokens))
                .child(pill_chip(
                    format!("{}", snapshot.grants.len()),
                    tokens.ai_amber,
                    tokens,
                )),
        );

        for (idx, grant) in snapshot.grants.iter().enumerate() {
            let sock = grant.socket_path.clone();
            let gid = grant.grant_id.clone();
            grants_section = grants_section.child(
                div()
                    .id(("ai-live-grant", idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .p(px(9.0))
                    .rounded(px(8.0))
                    .bg(tokens.tint(tokens.bg_base, 0.50))
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .min_w_0()
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(tokens.text_primary)
                                    .truncate()
                                    .child(format!("{} @ {}", grant.tool, grant.host)),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(9.5))
                                    .text_color(tokens.text_muted)
                                    .truncate()
                                    .child(format!("expires {}", grant.expires_at)),
                            ),
                    )
                    .child(
                        tinted_button(
                            ("ai-revoke-grant", idx),
                            "Revoke",
                            tokens.status_err,
                            tokens,
                        )
                        .on_click(cx.listener(
                            move |this, _ev, _window, cx| {
                                match this
                                    .core
                                    .ai_control
                                    .revoke_live_grant(sock.clone(), gid.clone())
                                {
                                    Ok(()) => this.push_toast_with_level(
                                        ToastLevel::Info,
                                        "Revoked active AI grant",
                                    ),
                                    Err(err) => this.push_toast_with_level(
                                        ToastLevel::Error,
                                        format!("Revoke failed: {err}"),
                                    ),
                                }
                                cx.notify();
                            },
                        )),
                    ),
            );
        }

        left_scroll = left_scroll.child(grants_section);
    }

    let detail = if let Some(live_item) = live_approvals.get(selected_idx) {
        render_live_approval_detail(live_item, tokens, cx)
    } else if selected_idx >= offset
        && let Some(local_prop) = local_proposals.get(selected_idx - offset)
    {
        render_local_proposal_detail(local_prop, tokens, cx)
    } else {
        render_connected_idle_detail(snapshot, tokens, cx)
    };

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
                    250.0,
                    420.0,
                )))
                .flex_shrink_0()
                .min_h_0()
                .overflow_hidden()
                .child(left_scroll),
        )
        .child(col_resize_handle(
            "ai-queue-col-resize",
            ResizeTarget::AiQueueCol,
            ws,
            tokens,
            cx,
        ))
        .child(detail)
        .into_any_element()
}
