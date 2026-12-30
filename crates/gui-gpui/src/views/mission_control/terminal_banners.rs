//! Inline AI Jail approval gates and AI Handoff banner rendered inside `Card-LivingTerminal`.

use bssh_gui_core::ai_control::{LiveApprovalItem, LiveHandoffItem};
use bssh_gui_core::app_core::AiProposalItem;
use bssh_gui_core::events::WorkspaceMode;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::risk_badge;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_live_approval_banner(
    approval: LiveApprovalItem,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let hover_wash = tokens.hover_wash();
    let req_id = approval.request_id.clone();
    let sock_path = approval.socket_path.clone();
    let host_label = approval.host.clone();
    let cta_hover = tokens.tint(tokens.cta_bg, 0.88);

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .mx(px(14.0))
        .mb(px(10.0))
        .px(px(14.0))
        .py(px(10.0))
        .rounded(px(14.0))
        .bg(if tokens.is_light() {
            tokens.tint(tokens.ai_amber, 0.12)
        } else {
            tokens.tint(tokens.bg_elevated, 0.96)
        })
        .border_1()
        .border_color(tokens.tint(tokens.ai_amber, 0.36))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .min_w_0()
                .flex_1()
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
                        .border_color(tokens.tint(tokens.ai_amber, 0.36))
                        .flex_shrink_0()
                        .child(icon("cpu", 14.0, tokens.ai_amber)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.ai_amber)
                                        .whitespace_nowrap()
                                        .child(format!(
                                            "AI JAIL GATE · {} · {}",
                                            approval.host, approval.client
                                        )),
                                )
                                .child(risk_badge(&approval.risk_level, tokens)),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.0))
                                .text_color(tokens.text_primary)
                                .truncate()
                                .child(approval.command.clone()),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .flex_shrink_0()
                .child(
                    div()
                        .id("mc-ai-inspect-live")
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(px(28.0))
                        .px(px(10.0))
                        .rounded_full()
                        .bg(tokens.tint(tokens.ai_amber, 0.10))
                        .border_1()
                        .border_color(tokens.tint(tokens.ai_amber, 0.36))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.ai_amber)
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_wash))
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            let ws_name = this.core.active_workspace.clone();
                            this.core.ai_control.refresh_for_workspace(&ws_name);
                            this.ai_jail_tab = 0;
                            this.selected_ai_index = 0;
                            this.core.set_mode(WorkspaceMode::AiJail);
                            cx.notify();
                        }))
                        .child("Inspect"),
                )
                .child(
                    div()
                        .id("mc-ai-approve-live-btn")
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .h(px(28.0))
                        .px(px(11.0))
                        .rounded_full()
                        .bg(tokens.cta_bg)
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.cta_fg)
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .hover(move |s| s.bg(cta_hover))
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            match this.core.ai_control.decide_live_approval(
                                sock_path.clone(),
                                req_id.clone(),
                                true,
                                None,
                            ) {
                                Ok(()) => {
                                    this.push_toast(format!("Approved MCP request on {host_label}"))
                                }
                                Err(err) => this.push_toast(format!("Approval failed: {err}")),
                            }
                            cx.notify();
                        }))
                        .child(icon("check", 12.0, tokens.cta_fg))
                        .child("Approve"),
                ),
        )
        .into_any_element()
}

pub(super) fn render_local_proposal_banner(
    proposal_idx: usize,
    proposal: &AiProposalItem,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let hover_wash = tokens.hover_wash();
    let proposal_id = proposal.id;
    let cta_hover = tokens.tint(tokens.cta_bg, 0.88);

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .mx(px(14.0))
        .mb(px(10.0))
        .px(px(14.0))
        .py(px(10.0))
        .rounded(px(14.0))
        .bg(if tokens.is_light() {
            tokens.tint(tokens.ai_amber, 0.12)
        } else {
            tokens.tint(tokens.bg_elevated, 0.96)
        })
        .border_1()
        .border_color(tokens.tint(tokens.ai_amber, 0.36))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .min_w_0()
                .flex_1()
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
                        .border_color(tokens.tint(tokens.ai_amber, 0.36))
                        .flex_shrink_0()
                        .child(icon("cpu", 14.0, tokens.ai_amber)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.ai_amber)
                                        .whitespace_nowrap()
                                        .child(format!("AI JAIL GATE · {}", proposal.host)),
                                )
                                .child(risk_badge(&proposal.risk_level, tokens)),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.0))
                                .text_color(tokens.text_primary)
                                .truncate()
                                .child(proposal.command.clone()),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .flex_shrink_0()
                .child(
                    div()
                        .id("mc-ai-inspect-diff")
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(px(28.0))
                        .px(px(10.0))
                        .rounded_full()
                        .bg(tokens.tint(tokens.ai_amber, 0.10))
                        .border_1()
                        .border_color(tokens.tint(tokens.ai_amber, 0.36))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.ai_amber)
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_wash))
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            this.selected_ai_index = proposal_idx;
                            this.core.set_mode(WorkspaceMode::AiJail);
                            cx.notify();
                        }))
                        .child("Inspect Diff"),
                )
                .child(
                    div()
                        .id("mc-ai-approve-btn")
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .h(px(28.0))
                        .px(px(11.0))
                        .rounded_full()
                        .bg(tokens.cta_bg)
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.cta_fg)
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .hover(move |s| s.bg(cta_hover))
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            this.core.approve_ai_proposal(proposal_id, true);
                            cx.notify();
                        }))
                        .child(icon("check", 12.0, tokens.cta_fg))
                        .child("Approve"),
                ),
        )
        .into_any_element()
}

pub(super) fn render_ai_handoff_banner(
    handoff: LiveHandoffItem,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let hover_wash = tokens.hover_wash();
    let handoff_accept = handoff.clone();
    let handoff_dismiss_id = handoff.handoff_id.clone();
    let cta_hover = tokens.tint(tokens.cta_bg, 0.88);

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .mx(px(14.0))
        .mb(px(10.0))
        .px(px(14.0))
        .py(px(10.0))
        .rounded(px(14.0))
        .bg(tokens.tint(tokens.accent_sage, 0.10))
        .border_1()
        .border_color(tokens.tint(tokens.accent_sage, 0.36))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(8.0))
                        .bg(tokens.tint(tokens.accent_sage, 0.16))
                        .border_1()
                        .border_color(tokens.tint(tokens.accent_sage, 0.36))
                        .flex_shrink_0()
                        .child(icon("terminal", 14.0, tokens.accent_sage)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.accent_sage)
                                        .whitespace_nowrap()
                                        .child(format!(
                                            "AI HANDOFF · {} · {}",
                                            handoff.host, handoff.client
                                        )),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(9.5))
                                        .text_color(tokens.text_muted)
                                        .whitespace_nowrap()
                                        .child("PRE-FILL ONLY"),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(tokens.text_primary)
                                .truncate()
                                .child(handoff.summary.clone()),
                        )
                        .when_some(handoff.suggested_command.clone(), |el, cmd| {
                            el.child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.5))
                                    .text_color(tokens.text_secondary)
                                    .truncate()
                                    .child(format!("$ {cmd}")),
                            )
                        }),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .flex_shrink_0()
                .child(
                    div()
                        .id("mc-ai-handoff-dismiss")
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(px(28.0))
                        .px(px(10.0))
                        .rounded_full()
                        .bg(tokens.tint(tokens.text_primary, 0.05))
                        .border_1()
                        .border_color(tokens.border_subtle)
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_secondary)
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_wash))
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            this.core.ai_control.dismiss_handoff(&handoff_dismiss_id);
                            cx.notify();
                        }))
                        .child("Dismiss"),
                )
                .child(
                    div()
                        .id("mc-ai-handoff-accept")
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .h(px(28.0))
                        .px(px(11.0))
                        .rounded_full()
                        .bg(tokens.cta_bg)
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.cta_fg)
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .hover(move |s| s.bg(cta_hover))
                        .on_click(cx.listener(move |this, _ev, window, cx| {
                            match this.core.accept_ai_handoff(&handoff_accept) {
                                Ok(msg) => {
                                    this.push_toast(msg);
                                    window.focus(&this.focus_handle, cx);
                                }
                                Err(err) => {
                                    this.push_toast(format!("Handoff failed: {err}"));
                                }
                            }
                            cx.notify();
                        }))
                        .child(icon("terminal", 12.0, tokens.cta_fg))
                        .child("Open & Pre-fill"),
                ),
        )
        .into_any_element()
}
