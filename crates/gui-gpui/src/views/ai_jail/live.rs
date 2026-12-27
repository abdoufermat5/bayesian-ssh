//! Connected idle telemetry stream, disconnected idle gate, and local proposal detail views.

use bssh_gui_core::ai_control::LiveAiSnapshot;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, primary_cta_button, risk_badge, sculpted_card, section_eyebrow,
    tinted_button,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_connected_idle_detail(
    snapshot: &LiveAiSnapshot,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .pb(px(10.0))
        .border_b_1()
        .border_color(tokens.border_subtle)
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
                        .w(px(34.0))
                        .h(px(34.0))
                        .rounded(px(9.0))
                        .bg(tokens.tint(tokens.status_ok, 0.14))
                        .border_1()
                        .border_color(tokens.tint(tokens.status_ok, 0.34))
                        .child(icon("check", 16.0, tokens.status_ok)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_primary)
                                .child(format!(
                                    "{} Active MCP Agent(s) Subscribed — Approval Queue Clear",
                                    snapshot.runs.len()
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(tokens.text_secondary)
                                .child(
                                    "Streaming live tool calls, circuit-breaker states, and handoffs over Unix IPC.",
                                ),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    ghost_button(
                        "ai-idle-to-sandbox",
                        "Sandbox Tester",
                        tokens.text_primary,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.ai_jail_tab = 2;
                        cx.notify();
                    })),
                )
                .child(
                    ghost_button(
                        "ai-idle-to-audit",
                        "Signed Audit",
                        tokens.accent_sage,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.ai_jail_tab = 3;
                        cx.notify();
                    })),
                ),
        );

    let feed = if snapshot.activity.is_empty() {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .child(icon("zap", 18.0, tokens.text_muted))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(tokens.text_secondary)
                    .child(
                        "Waiting for live agent events — tool calls will stream here in real time.",
                    ),
            )
            .into_any_element()
    } else {
        let mut scroll = div()
            .id("ai-live-activity-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(5.0))
            .overflow_y_scroll();

        for (idx, ev) in snapshot.activity.iter().enumerate() {
            let accent = match ev.severity.as_str() {
                "ok" => tokens.status_ok,
                "warn" => tokens.ai_amber,
                "err" => tokens.status_err,
                _ => tokens.accent_steel,
            };
            scroll = scroll.child(
                div()
                    .id(("ai-live-activity-row", idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(7.0))
                    .bg(tokens.tint(tokens.bg_base, 0.54))
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.0))
                                    .text_color(tokens.text_muted)
                                    .whitespace_nowrap()
                                    .child(ev.ts.clone()),
                            )
                            .child(pill_chip(ev.kind.clone(), accent, tokens))
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.5))
                                    .text_color(tokens.text_primary)
                                    .truncate()
                                    .child(ev.summary.clone()),
                            ),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(9.5))
                            .text_color(tokens.text_muted)
                            .whitespace_nowrap()
                            .flex_shrink_0()
                            .child(ev.client.clone()),
                    ),
            );
        }

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(section_eyebrow("LIVE AGENT TELEMETRY STREAM", tokens))
                    .child(pill_chip(
                        format!("{} events", snapshot.activity.len()),
                        tokens.accent_sage,
                        tokens,
                    )),
            )
            .child(scroll)
            .into_any_element()
    };

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .p(px(16.0))
        .gap(px(12.0))
        .child(header)
        .child(feed)
        .into_any_element()
}

pub(super) fn render_idle_gate(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mcp_cmd = format!("bssh ai mcp --env {}", ws.core.active_workspace);
    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .p(px(28.0))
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
                        .child("No Live MCP Agents Connected"),
                )
                .child(
                    div()
                        .max_w(px(520.0))
                        .text_size(px(12.0))
                        .text_color(tokens.text_secondary)
                        .child(
                            "Install the bssh MCP server into Claude Code, Cursor, VS Code, Codex, or Antigravity — or launch an MCP session directly. Live approval gates, grants, and kill switches connect automatically over the local Unix control socket.",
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
                        .child(mcp_cmd),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    primary_cta_button("ai-empty-install-mcp", "Configure MCP Clients", tokens)
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            let ws_name = this.core.active_workspace.clone();
                            this.core.ai_control.refresh_for_workspace(&ws_name);
                            this.ai_jail_tab = 1;
                            cx.notify();
                        })),
                )
                .child(
                    ghost_button(
                        "ai-empty-test-sandbox",
                        "Test Command in Sandbox",
                        tokens.text_primary,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.ai_jail_tab = 2;
                        this.ai_sandbox_focused = true;
                        cx.notify();
                    })),
                ),
        )
        .into_any_element()
}

pub(super) fn render_local_proposal_detail(
    prop: &bssh_gui_core::app_core::AiProposalItem,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let prop_id = prop.id;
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
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(14.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child(prop.reason.clone()),
                )
                .child(risk_badge(&prop.risk_level, tokens)),
        )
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
                .child(prop.command.clone()),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .gap(px(10.0))
                .child(
                    tinted_button("ai-local-deny-btn", "Deny", tokens.status_err, tokens).on_click(
                        cx.listener(move |this, _ev, _window, cx| {
                            this.core.approve_ai_proposal(prop_id, false);
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    primary_cta_button("ai-local-approve-btn", "Approve", tokens).on_click(
                        cx.listener(move |this, _ev, _window, cx| {
                            this.core.approve_ai_proposal(prop_id, true);
                            cx.notify();
                        }),
                    ),
                ),
        )
        .into_any_element()
}

// =========================================================================
// TAB 1: MCP Client Detection & 1-Click Installer
// =========================================================================
