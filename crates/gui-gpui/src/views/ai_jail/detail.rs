//! Live MCP approval request detail pane with diff preview, grant, approve, and deny actions.

use bssh_gui_core::ai_control::LiveApprovalItem;
use bssh_gui_core::events::ToastLevel;
use gpui::{AnyElement, Context, FontWeight, Rgba, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    pill_chip, primary_cta_button, risk_badge, sculpted_card, section_eyebrow, tinted_button,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_live_approval_detail(
    item: &LiveApprovalItem,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let sock_approve = item.socket_path.clone();
    let req_approve = item.request_id.clone();
    let host_approve = item.host.clone();

    let sock_deny = item.socket_path.clone();
    let req_deny = item.request_id.clone();
    let host_deny = item.host.clone();

    let mut risk_row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .child(risk_badge(&item.risk_level, tokens))
        .child(pill_chip(item.tier_label.clone(), tokens.ai_amber, tokens))
        .child(pill_chip(item.tool.clone(), tokens.accent_steel, tokens));

    for tag in &item.risk_tags {
        risk_row = risk_row.child(pill_chip(tag.clone(), tokens.text_secondary, tokens));
    }

    let diff_section = if !item.diff_preview.trim().is_empty() {
        let mut diff_box = div()
            .id("ai-live-diff-scroll")
            .flex()
            .flex_col()
            .w_full()
            .p(px(10.0))
            .gap(px(2.0))
            .rounded(px(9.0))
            .bg(tokens.bg_base)
            .border_1()
            .border_color(tokens.border_subtle)
            .overflow_y_scroll();

        for (line_idx, line) in item.diff_preview.lines().enumerate() {
            let (fg, bg) = if line.starts_with('+') && !line.starts_with("+++") {
                (tokens.status_ok, tokens.tint(tokens.status_ok, 0.08))
            } else if line.starts_with('-') && !line.starts_with("---") {
                (tokens.status_err, tokens.tint(tokens.status_err, 0.08))
            } else if line.starts_with("@@") {
                (tokens.accent_steel, tokens.tint(tokens.accent_steel, 0.08))
            } else {
                (tokens.text_secondary, Rgba::default())
            };
            diff_box = diff_box.child(
                div()
                    .id(("ai-live-diff-line", line_idx))
                    .px(px(6.0))
                    .py(px(1.5))
                    .rounded(px(4.0))
                    .bg(bg)
                    .font_family(FONT_MONO)
                    .text_size(px(11.0))
                    .text_color(fg)
                    .child(line.to_string()),
            );
        }

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(120.0))
            .gap(px(5.0))
            .child(section_eyebrow("CHANGE PLAN / DIFF PREVIEW", tokens))
            .child(diff_box)
            .into_any_element()
    } else {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .px(px(12.0))
            .py(px(9.0))
            .rounded(px(9.0))
            .bg(tokens.tint(tokens.bg_base, 0.6))
            .border_1()
            .border_color(tokens.border_subtle)
            .child(icon("shield", 13.0, tokens.accent_sage))
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(tokens.text_secondary)
                    .child("Single tool execution request — verified against active policy rules."),
            )
            .into_any_element()
    };

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .p(px(18.0))
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_start()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(15.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_primary)
                                .child(item.title.clone()),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.0))
                                .text_color(tokens.text_secondary)
                                .child(format!(
                                    "Host: {} · Client: {} · Expires: {}",
                                    item.host, item.client, item.expires_at
                                )),
                        ),
                )
                .child(pill_chip(
                    format!("req:{}", &item.request_id[..item.request_id.len().min(8)]),
                    tokens.text_muted,
                    tokens,
                )),
        )
        .child(risk_row)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(section_eyebrow("EXACT COMMAND / SUBJECT", tokens))
                .child(
                    div()
                        .w_full()
                        .px(px(12.0))
                        .py(px(10.0))
                        .rounded(px(9.0))
                        .bg(tokens.bg_base)
                        .border_1()
                        .border_color(tokens.tint(tokens.ai_amber, 0.36))
                        .font_family(FONT_MONO)
                        .text_size(px(12.0))
                        .text_color(tokens.text_primary)
                        .child(item.command.clone()),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(section_eyebrow("POLICY / AGENT REASON (UNTRUSTED)", tokens))
                .child(
                    div()
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .bg(tokens.tint(tokens.bg_base, 0.55))
                        .border_1()
                        .border_color(tokens.border_subtle)
                        .text_size(px(11.5))
                        .text_color(tokens.text_secondary)
                        .child(item.reason.clone()),
                ),
        )
        .child(diff_section)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .gap(px(10.0))
                .pt(px(8.0))
                .border_t_1()
                .border_color(tokens.border_subtle)
                .child(
                    tinted_button(
                        "ai-live-deny-btn",
                        "Deny Request",
                        tokens.status_err,
                        tokens,
                    )
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        match this.core.ai_control.decide_live_approval(
                            sock_deny.clone(),
                            req_deny.clone(),
                            false,
                            Some("denied by operator in bssh desktop".to_string()),
                        ) {
                            Ok(()) => this.push_toast_with_level(
                                ToastLevel::Warning,
                                format!("Denied MCP request on {host_deny}"),
                            ),
                            Err(err) => this.push_toast_with_level(
                                ToastLevel::Error,
                                format!("Deny failed: {err}"),
                            ),
                        }
                        cx.notify();
                    })),
                )
                .when_some(item.grant_tool, |row, grant_tool| {
                    let sock_grant = item.socket_path.clone();
                    let req_grant = item.request_id.clone();
                    let host_grant = item.host.clone();
                    row.child(
                        tinted_button(
                            "ai-live-grant-btn",
                            "Approve + 15m Grant",
                            tokens.ai_amber,
                            tokens,
                        )
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            match this.core.ai_control.decide_live_approval_with_grant(
                                sock_grant.clone(),
                                req_grant.clone(),
                                grant_tool,
                                host_grant.clone(),
                                15,
                            ) {
                                Ok(()) => this.push_toast_with_level(
                                    ToastLevel::Success,
                                    format!(
                                        "Approved + issued 15m grant for {grant_tool:?} on {host_grant}"
                                    ),
                                ),
                                Err(err) => this.push_toast_with_level(
                                    ToastLevel::Error,
                                    format!("Grant approval failed: {err}"),
                                ),
                            }
                            cx.notify();
                        })),
                    )
                })
                .child(
                    primary_cta_button("ai-live-approve-btn", "Approve Once", tokens).on_click(
                        cx.listener(move |this, _ev, _window, cx| {
                            match this.core.ai_control.decide_live_approval(
                                sock_approve.clone(),
                                req_approve.clone(),
                                true,
                                None,
                            ) {
                                Ok(()) => this.push_toast_with_level(
                                    ToastLevel::Success,
                                    format!("Signed & approved MCP request on {host_approve}"),
                                ),
                                Err(err) => this.push_toast_with_level(
                                    ToastLevel::Error,
                                    format!("Approval failed: {err}"),
                                ),
                            }
                            cx.notify();
                        }),
                    ),
                ),
        )
        .into_any_element()
}
