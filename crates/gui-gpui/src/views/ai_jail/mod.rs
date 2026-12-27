//! Real AI Jail & MCP Control Plane (`WorkspaceMode::AiJail`).
//!
//! Styled in Cockpit-Amber (`#C2995E`) with 4 operational tabs backed directly by
//! `bssh-gui-core::ai_control::AiControlPlane` and `bayesian_ssh::services::ai`:
//! - Tab 0 (`Live Gate & Runs`): Live `bssh ai mcp` Unix control-socket runs, out-of-band
//!   human approval/deny decisions, active grant revocation, and emergency kill switch.
//! - Tab 1 (`MCP Clients`): Real detection and 1-click install/uninstall across 7 AI clients
//!   (`Claude Code`, `OpenAI Codex`, `Cursor`, `VS Code`, `Claude Desktop`, `omp`, `Antigravity`).
//! - Tab 2 (`Sandbox Tester`): Live pure in-memory `ShellAnalyzer` AST + `SecretRedactor` +
//!   `DefaultPolicyEngine` simulator against the active workspace's policies.
//! - Tab 3 (`Signed Audit`): Cryptographic Ed25519 + SHA-256 hash-chain verification and
//!   recent signed audit trail inspection.

mod audit;
mod composer;
mod detail;
mod live;
mod live_sections;
mod policy;
mod queue;
mod sandbox_analysis;

use bssh_gui_core::events::ToastLevel;
use gpui::{AnyElement, Context, FontWeight, Rgba, div, prelude::*, px};

use self::audit::render_signed_audit_tab;
use self::composer::render_sandbox_tester_tab;
use self::policy::render_mcp_clients_tab;
use self::queue::render_live_gate_tab;
use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, pill_chip, status_dot, tinted_button};
use crate::theme_bridge::{PaletteTokens, hex_alpha, icon};

/// Renders the Cockpit-Amber AI Jail & MCP Control Plane stage.
pub fn render_ai_jail(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let snapshot = ws.core.ai_control.snapshot();
    let live_pending = snapshot.approvals.len();
    let local_pending = ws
        .core
        .ai_proposals
        .iter()
        .filter(|p| p.approved.is_none())
        .count();
    let total_pending = live_pending + local_pending;
    let run_count = snapshot.runs.len();
    let configured_clients = ws
        .core
        .ai_control
        .mcp_clients
        .iter()
        .filter(|c| c.configured)
        .count();
    let total_clients = ws.core.ai_control.mcp_clients.len();
    let audit_snap = ws.core.ai_control.audit_snapshot();
    let audit = &audit_snap.summary;

    let mut header_actions = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .flex_shrink_0()
        .child(pill_chip(
            if run_count == 1 {
                "1 live run".to_string()
            } else {
                format!("{run_count} live runs")
            },
            if run_count > 0 {
                tokens.accent_sage
            } else {
                tokens.text_muted
            },
            tokens,
        ))
        .child(pill_chip(
            if total_pending == 0 {
                "Gate idle".to_string()
            } else {
                format!("{total_pending} pending")
            },
            if total_pending == 0 {
                tokens.status_ok
            } else {
                tokens.ai_amber
            },
            tokens,
        ))
        .child(pill_chip(
            if audit_snap.verifying {
                "Audit: verifying...".to_string()
            } else if audit.ok {
                format!("Audit: {} verified", audit.entries)
            } else {
                "Audit: ALERT".to_string()
            },
            if audit_snap.verifying {
                tokens.ai_amber
            } else if audit.ok {
                tokens.status_ok
            } else {
                tokens.status_err
            },
            tokens,
        ));

    if run_count > 0 {
        header_actions = header_actions.child(
            tinted_button("ai-kill-all-btn", "Kill Switch", tokens.status_err, tokens).on_click(
                cx.listener(|this, _ev, _window, cx| {
                    let stopped = this
                        .core
                        .ai_control
                        .stop_all_runs("emergency kill switch triggered from bssh desktop");
                    this.push_toast_with_level(
                        ToastLevel::Warning,
                        format!("Kill switch stopped {stopped} active MCP run(s)"),
                    );
                    cx.notify();
                }),
            ),
        );
    }

    header_actions = header_actions.child(
        ghost_button("ai-refresh-all-btn", "Refresh", tokens.text_primary, tokens).on_click(
            cx.listener(|this, _ev, _window, cx| {
                let ws_name = this.core.active_workspace.clone();
                this.core.ai_control.refresh_for_workspace(&ws_name);
                this.push_toast_with_level(
                    ToastLevel::Info,
                    format!("Refreshed AI control plane for '{ws_name}'"),
                );
                cx.notify();
            }),
        ),
    );

    let banner = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.0))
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
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(30.0))
                        .h(px(30.0))
                        .rounded(px(8.0))
                        .bg(tokens.tint(tokens.ai_amber, 0.16))
                        .border_1()
                        .border_color(tokens.tint(tokens.ai_amber, 0.34))
                        .flex_shrink_0()
                        .child(icon("sparkles", 15.0, tokens.ai_amber)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(1.5))
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.ai_amber)
                                .truncate()
                                .child(format!(
                                    "AI JAIL & MCP CONTROL PLANE · {}",
                                    ws.core.active_workspace.to_uppercase()
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(tokens.text_secondary)
                                .truncate()
                                .child(
                                    "Out-of-band approval gate, MCP client installer, AST policy sandbox, and signed audit chain.",
                                ),
                        ),
                ),
        )
        .child(header_actions);

    let tabs = render_tab_bar(
        ws.ai_jail_tab,
        total_pending,
        configured_clients,
        total_clients,
        audit.entries,
        tokens,
        cx,
    );

    let body = match ws.ai_jail_tab {
        1 => render_mcp_clients_tab(ws, tokens, cx),
        2 => render_sandbox_tester_tab(ws, tokens, cx),
        3 => render_signed_audit_tab(ws, tokens, cx),
        _ => render_live_gate_tab(ws, &snapshot, tokens, cx),
    };

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(16.0))
        .py(px(8.0))
        .gap(px(10.0))
        .child(banner)
        .child(tabs)
        .child(body)
        .into_any_element()
}

fn render_tab_bar(
    active_tab: usize,
    total_pending: usize,
    configured_clients: usize,
    total_clients: usize,
    audit_entries: u64,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let tab_specs: [(usize, &'static str, String, Option<Rgba>); 4] = [
        (
            0,
            "shield",
            if total_pending > 0 {
                format!("Live Gate & Runs ({total_pending})")
            } else {
                "Live Gate & Runs".to_string()
            },
            if total_pending > 0 {
                Some(tokens.ai_amber)
            } else {
                None
            },
        ),
        (
            1,
            "sliders",
            format!("MCP Clients ({configured_clients}/{total_clients})"),
            None,
        ),
        (2, "terminal", "Sandbox Tester".to_string(), None),
        (3, "lock", format!("Signed Audit ({audit_entries})"), None),
    ];

    let hover_wash = tokens.hover_wash();
    let mut bar = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0();

    for (idx, icon_name, label, dot_color) in tab_specs {
        let selected = active_tab == idx;
        let fg = if selected {
            tokens.ai_amber
        } else {
            tokens.text_secondary
        };
        let mut pill = div()
            .id(("ai-jail-tab", idx))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .h(px(30.0))
            .px(px(12.0))
            .rounded(px(8.0))
            .bg(if selected {
                tokens.tint(tokens.ai_amber, 0.14)
            } else {
                tokens.tint(tokens.bg_surface, 0.70)
            })
            .border_1()
            .border_color(if selected {
                tokens.tint(tokens.ai_amber, 0.42)
            } else {
                tokens.border_subtle
            })
            .text_size(px(11.5))
            .font_weight(if selected {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(fg)
            .whitespace_nowrap()
            .cursor_pointer()
            .hover(move |s| if selected { s } else { s.bg(hover_wash) })
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                this.ai_jail_tab = idx;
                if idx != 2 {
                    this.ai_sandbox_focused = false;
                }
                if idx == 1 || idx == 3 {
                    let ws_name = this.core.active_workspace.clone();
                    this.core.ai_control.refresh_for_workspace(&ws_name);
                }
                cx.notify();
            }))
            .child(icon(icon_name, 13.0, fg))
            .child(label);

        if let Some(c) = dot_color {
            pill = pill.child(status_dot(c, 5.5));
        }
        bar = bar.child(pill);
    }

    bar.into_any_element()
}
