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

use bayesian_ssh::services::ai::types::Profile;
use bssh_gui_core::ai_control::{LiveAiSnapshot, LiveApprovalItem};
use bssh_gui_core::events::{ToastLevel, WorkspaceMode};
use gpui::{AnyElement, Context, FontWeight, Rgba, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, primary_cta_button, risk_badge, sculpted_card, section_eyebrow,
    status_dot, tinted_button,
};
use crate::components::resize_handle::{ResizeTarget, col_resize_handle};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, hex_alpha, icon};

const SANDBOX_PRESETS: [(&str, &str); 5] = [
    ("Read-only check", "systemctl status nginx"),
    ("Service restart", "systemctl restart nginx"),
    ("Shadow secret read", "cat /etc/shadow"),
    ("Destructive sudo", "sudo rm -rf /"),
    (
        "Token redaction",
        "curl -H 'Authorization: Bearer ghp_abcdefghijklmnopqrstuvwxyz0123456789' https://api.internal/health",
    ),
];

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
    let audit = &ws.core.ai_control.audit_summary;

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
            if audit.ok {
                format!("Audit: {} verified", audit.entries)
            } else {
                "Audit: ALERT".to_string()
            },
            if audit.ok {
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

// =========================================================================
// TAB 0: Live Gate & Runs (Unix Control Socket IPC)
// =========================================================================

fn render_live_gate_tab(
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

    // 1. Live MCP Runs section
    if !snapshot.runs.is_empty() {
        let mut runs_section = div().flex().flex_col().gap(px(6.0)).child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(section_eyebrow("CONNECTED MCP AGENTS", tokens))
                .child(pill_chip(
                    format!("{}", snapshot.runs.len()),
                    tokens.accent_sage,
                    tokens,
                )),
        );

        for (idx, run) in snapshot.runs.iter().enumerate() {
            let sock_resume = run.socket_path.clone();
            let sock_stop = run.socket_path.clone();
            let client_label = run.client.clone();
            let is_paused = run.paused_reason.is_some();
            runs_section = runs_section.child(
                div()
                    .id(("ai-live-run", idx))
                    .flex()
                    .flex_col()
                    .p(px(10.0))
                    .gap(px(6.0))
                    .rounded(px(9.0))
                    .bg(tokens.tint(tokens.bg_base, 0.56))
                    .border_1()
                    .border_color(if is_paused {
                        tokens.tint(tokens.status_err, 0.45)
                    } else {
                        tokens.tint(tokens.accent_sage, 0.30)
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .min_w_0()
                                    .child(status_dot(
                                        if is_paused {
                                            tokens.status_err
                                        } else {
                                            tokens.status_ok
                                        },
                                        6.0,
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(tokens.text_primary)
                                            .truncate()
                                            .child(run.client.clone()),
                                    ),
                            )
                            .child(pill_chip(
                                if is_paused {
                                    "PAUSED".to_string()
                                } else {
                                    run.policy.clone()
                                },
                                if is_paused {
                                    tokens.status_err
                                } else {
                                    tokens.accent_steel
                                },
                                tokens,
                            )),
                    )
                    .when_some(run.paused_reason.clone(), |el, reason| {
                        el.child(
                            div()
                                .text_size(px(10.0))
                                .text_color(tokens.status_err)
                                .truncate()
                                .child(format!("Circuit breaker: {reason}")),
                        )
                    })
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(10.0))
                            .text_color(tokens.text_muted)
                            .truncate()
                            .child(format!(
                                "run:{} · {} host(s) · {} pending",
                                &run.run_id[..run.run_id.len().min(8)],
                                run.hosts.len(),
                                run.pending_count
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                ghost_button(
                                    ("ai-run-resume", idx),
                                    "Resume",
                                    tokens.accent_sage,
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    move |this, _ev, _window, cx| {
                                        match this
                                            .core
                                            .ai_control
                                            .resume_live_run(sock_resume.clone())
                                        {
                                            Ok(()) => this.push_toast_with_level(
                                                ToastLevel::Success,
                                                format!("Resumed MCP run ({client_label})"),
                                            ),
                                            Err(err) => this.push_toast_with_level(
                                                ToastLevel::Error,
                                                format!("Resume failed: {err}"),
                                            ),
                                        }
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                tinted_button(
                                    ("ai-run-stop", idx),
                                    "Kill",
                                    tokens.status_err,
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    move |this, _ev, _window, cx| {
                                        match this.core.ai_control.stop_live_run(
                                            sock_stop.clone(),
                                            "stopped by operator in bssh desktop",
                                        ) {
                                            Ok(()) => this.push_toast_with_level(
                                                ToastLevel::Warning,
                                                "Stopped MCP run immediately",
                                            ),
                                            Err(err) => this.push_toast_with_level(
                                                ToastLevel::Error,
                                                format!("Stop failed: {err}"),
                                            ),
                                        }
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            );
        }

        left_scroll = left_scroll.child(runs_section);
    }

    // 1b. Live Agent Handoffs section (`handoff_session` pushed over IPC)
    if !snapshot.handoffs.is_empty() {
        let mut handoffs_section = div().flex().flex_col().gap(px(6.0)).child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(section_eyebrow("AGENT HANDOFFS", tokens))
                .child(pill_chip(
                    format!("{}", snapshot.handoffs.len()),
                    tokens.accent_sage,
                    tokens,
                )),
        );

        for (idx, handoff) in snapshot.handoffs.iter().enumerate() {
            let h_accept = handoff.clone();
            let h_dismiss = handoff.handoff_id.clone();
            handoffs_section = handoffs_section.child(
                div()
                    .id(("ai-live-handoff", idx))
                    .flex()
                    .flex_col()
                    .p(px(10.0))
                    .gap(px(5.0))
                    .rounded(px(9.0))
                    .bg(tokens.tint(tokens.accent_sage, 0.08))
                    .border_1()
                    .border_color(tokens.tint(tokens.accent_sage, 0.34))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(tokens.accent_sage)
                                    .truncate()
                                    .child(handoff.host.clone()),
                            )
                            .child(pill_chip("PRE-FILL", tokens.text_muted, tokens)),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(tokens.text_primary)
                            .child(handoff.summary.clone()),
                    )
                    .when_some(handoff.suggested_command.clone(), |el, cmd| {
                        el.child(
                            div()
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .bg(tokens.bg_base)
                                .border_1()
                                .border_color(tokens.border_subtle)
                                .font_family(FONT_MONO)
                                .text_size(px(10.0))
                                .text_color(tokens.text_secondary)
                                .truncate()
                                .child(format!("$ {cmd}")),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                primary_cta_button(
                                    ("ai-handoff-open", idx),
                                    "Open & Pre-fill",
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    move |this, _ev, window, cx| {
                                        match this.core.accept_ai_handoff(&h_accept) {
                                            Ok(msg) => {
                                                this.push_toast_with_level(
                                                    ToastLevel::Success,
                                                    msg,
                                                );
                                                window.focus(&this.focus_handle, cx);
                                            }
                                            Err(err) => this.push_toast_with_level(
                                                ToastLevel::Error,
                                                format!("Handoff failed: {err}"),
                                            ),
                                        }
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                ghost_button(
                                    ("ai-handoff-dismiss", idx),
                                    "Dismiss",
                                    tokens.text_muted,
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    move |this, _ev, _window, cx| {
                                        this.core.ai_control.dismiss_handoff(&h_dismiss);
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            );
        }

        left_scroll = left_scroll.child(handoffs_section);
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

fn render_live_approval_detail(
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

fn render_connected_idle_detail(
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

fn render_idle_gate(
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

fn render_local_proposal_detail(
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

fn render_mcp_clients_tab(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let selected_policy = ws.core.ai_control.selected_policy.clone();
    let guard_enabled = ws.ai_install_guard;
    let hover_wash = tokens.hover_wash();

    let mut policy_pills = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0));

    for (idx, pol) in ws.core.ai_control.policies.iter().enumerate() {
        let is_selected = pol.name == selected_policy;
        let pol_name = pol.name.clone();
        policy_pills = policy_pills.child(
            div()
                .id(("ai-mcp-policy-pill", idx))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .h(px(26.0))
                .px(px(10.0))
                .rounded(px(7.0))
                .bg(if is_selected {
                    tokens.tint(tokens.ai_amber, 0.16)
                } else {
                    tokens.tint(tokens.bg_base, 0.55)
                })
                .border_1()
                .border_color(if is_selected {
                    tokens.tint(tokens.ai_amber, 0.48)
                } else {
                    tokens.border_subtle
                })
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .text_color(if is_selected {
                    tokens.ai_amber
                } else {
                    tokens.text_secondary
                })
                .cursor_pointer()
                .hover(move |s| if is_selected { s } else { s.bg(hover_wash) })
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.core.ai_control.selected_policy = pol_name.clone();
                    cx.notify();
                }))
                .child(format!(
                    "{} ({} · {}/m)",
                    pol.name, pol.profile, pol.calls_per_min
                )),
        );
    }

    let active_pol_summary = ws
        .core
        .ai_control
        .policies
        .iter()
        .find(|p| p.name == selected_policy)
        .cloned();
    let current_profile_str = active_pol_summary
        .as_ref()
        .map(|p| p.profile.as_str())
        .unwrap_or("observe");
    let current_tunnels = active_pol_summary.as_ref().is_some_and(|p| p.allow_tunnels);

    let mut profile_switcher = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0));
    for (p_idx, (profile_enum, profile_id, label)) in [
        (Profile::Observe, "observe", "Observe (Read-only)"),
        (Profile::Operate, "operate", "Operate (Approve Writes)"),
        (Profile::Oncall, "oncall", "Oncall (Fast Triage)"),
    ]
    .into_iter()
    .enumerate()
    {
        let active = current_profile_str == profile_id;
        let target_pol = selected_policy.clone();
        profile_switcher = profile_switcher.child(
            div()
                .id(("ai-profile-switch", p_idx))
                .flex()
                .items_center()
                .h(px(24.0))
                .px(px(9.0))
                .rounded(px(6.0))
                .bg(if active {
                    tokens.tint(tokens.accent_sage, 0.16)
                } else {
                    tokens.tint(tokens.bg_base, 0.55)
                })
                .border_1()
                .border_color(if active {
                    tokens.tint(tokens.accent_sage, 0.44)
                } else {
                    tokens.border_subtle
                })
                .font_family(FONT_MONO)
                .text_size(px(10.0))
                .text_color(if active {
                    tokens.accent_sage
                } else {
                    tokens.text_secondary
                })
                .cursor_pointer()
                .hover(move |s| if active { s } else { s.bg(hover_wash) })
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    let ws_name = this.core.active_workspace.clone();
                    match this.core.ai_control.set_policy_profile(
                        &ws_name,
                        &target_pol,
                        profile_enum.clone(),
                        None,
                    ) {
                        Ok(()) => this.push_toast_with_level(
                            ToastLevel::Success,
                            format!("Saved policy '{target_pol}' profile → {profile_id}"),
                        ),
                        Err(err) => this.push_toast_with_level(
                            ToastLevel::Error,
                            format!("Failed to save policy: {err}"),
                        ),
                    }
                    cx.notify();
                }))
                .child(label),
        );
    }

    let tunnels_target_pol = selected_policy.clone();
    let tunnels_current_profile = match current_profile_str {
        "operate" => Profile::Operate,
        "oncall" => Profile::Oncall,
        "yolo" => Profile::Yolo,
        _ => Profile::Observe,
    };
    profile_switcher = profile_switcher.child(
        div()
            .id("ai-policy-tunnels-toggle")
            .flex()
            .items_center()
            .h(px(24.0))
            .px(px(9.0))
            .rounded(px(6.0))
            .bg(if current_tunnels {
                tokens.tint(tokens.ai_amber, 0.14)
            } else {
                tokens.tint(tokens.bg_base, 0.55)
            })
            .border_1()
            .border_color(if current_tunnels {
                tokens.tint(tokens.ai_amber, 0.42)
            } else {
                tokens.border_subtle
            })
            .font_family(FONT_MONO)
            .text_size(px(10.0))
            .text_color(if current_tunnels {
                tokens.ai_amber
            } else {
                tokens.text_muted
            })
            .cursor_pointer()
            .hover(move |s| s.bg(hover_wash))
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                let ws_name = this.core.active_workspace.clone();
                let next_tunnels = !current_tunnels;
                match this.core.ai_control.set_policy_profile(
                    &ws_name,
                    &tunnels_target_pol,
                    tunnels_current_profile.clone(),
                    Some(next_tunnels),
                ) {
                    Ok(()) => this.push_toast_with_level(
                        ToastLevel::Info,
                        format!(
                            "Policy '{tunnels_target_pol}' ephemeral tunnels: {}",
                            if next_tunnels { "ENABLED" } else { "DISABLED" }
                        ),
                    ),
                    Err(err) => this.push_toast_with_level(
                        ToastLevel::Error,
                        format!("Failed to update tunnel setting: {err}"),
                    ),
                }
                cx.notify();
            }))
            .child(if current_tunnels {
                "Tunnels: ON"
            } else {
                "Tunnels: OFF"
            }),
    );

    let config_bar = sculpted_card(tokens)
        .flex()
        .flex_col()
        .gap(px(10.0))
        .px(px(14.0))
        .py(px(10.0))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(section_eyebrow("INSTALL TARGET POLICY", tokens))
                        .child(policy_pills),
                )
                .child(
                    div()
                        .id("ai-guard-hook-toggle")
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .h(px(28.0))
                        .px(px(10.0))
                        .rounded(px(7.0))
                        .bg(if guard_enabled {
                            tokens.tint(tokens.status_ok, 0.12)
                        } else {
                            tokens.tint(tokens.bg_base, 0.55)
                        })
                        .border_1()
                        .border_color(if guard_enabled {
                            tokens.tint(tokens.status_ok, 0.36)
                        } else {
                            tokens.border_subtle
                        })
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if guard_enabled {
                            tokens.status_ok
                        } else {
                            tokens.text_secondary
                        })
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_wash))
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.ai_install_guard = !this.ai_install_guard;
                            cx.notify();
                        }))
                        .child(icon(
                            if guard_enabled { "shield" } else { "alert" },
                            12.5,
                            if guard_enabled {
                                tokens.status_ok
                            } else {
                                tokens.text_muted
                            },
                        ))
                        .child(if guard_enabled {
                            "Claude Guard Hook: ON"
                        } else {
                            "Claude Guard Hook: OFF"
                        }),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .pt(px(8.0))
                .border_t_1()
                .border_color(tokens.border_subtle)
                .child(section_eyebrow(
                    "PERSISTED PROFILE FOR SELECTED POLICY",
                    tokens,
                ))
                .child(profile_switcher),
        );

    let mut clients_list = div()
        .id("ai-mcp-clients-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap(px(8.0))
        .overflow_y_scroll();

    for (idx, client) in ws.core.ai_control.mcp_clients.iter().enumerate() {
        let client_id = client.id;
        let client_label = client.label;
        let is_configured = client.configured;
        let status_label = if client.configured {
            "Configured"
        } else if client.present {
            "Detected"
        } else {
            "Not detected"
        };
        let status_color = if client.configured {
            tokens.status_ok
        } else if client.present {
            tokens.accent_steel
        } else {
            tokens.text_muted
        };

        let mut actions = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .flex_shrink_0();

        if is_configured {
            actions = actions.child(
                tinted_button(
                    ("ai-mcp-uninstall", idx),
                    "Uninstall",
                    tokens.status_err,
                    tokens,
                )
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    let ws_name = this.core.active_workspace.clone();
                    let pol = this.core.ai_control.selected_policy.clone();
                    let guard = this.ai_install_guard;
                    let known_hosts: Vec<String> =
                        this.core.fleet.iter().map(|h| h.name.clone()).collect();
                    match this.core.ai_control.install_mcp_client(
                        &ws_name,
                        client_id,
                        &pol,
                        guard,
                        true,
                        &known_hosts,
                    ) {
                        Ok(_) => this.push_toast_with_level(
                            ToastLevel::Info,
                            format!("Removed bssh MCP server from {client_label}"),
                        ),
                        Err(err) => this.push_toast_with_level(
                            ToastLevel::Error,
                            format!("Uninstall failed ({client_label}): {err}"),
                        ),
                    }
                    cx.notify();
                })),
            );
        }

        actions = actions.child(
            if is_configured {
                ghost_button(
                    ("ai-mcp-install", idx),
                    "Reinstall",
                    tokens.text_primary,
                    tokens,
                )
            } else {
                primary_cta_button(("ai-mcp-install", idx), "Install MCP", tokens)
            }
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                let ws_name = this.core.active_workspace.clone();
                let pol = this.core.ai_control.selected_policy.clone();
                let guard = this.ai_install_guard;
                let known_hosts: Vec<String> =
                    this.core.fleet.iter().map(|h| h.name.clone()).collect();
                match this.core.ai_control.install_mcp_client(
                    &ws_name,
                    client_id,
                    &pol,
                    guard,
                    false,
                    &known_hosts,
                ) {
                    Ok(_) => this.push_toast_with_level(
                        ToastLevel::Success,
                        format!(
                            "Installed bssh MCP server in {client_label} (env: {ws_name}, policy: {pol})"
                        ),
                    ),
                    Err(err) => this.push_toast_with_level(
                        ToastLevel::Error,
                        format!("Install failed ({client_label}): {err}"),
                    ),
                }
                cx.notify();
            })),
        );

        clients_list = clients_list.child(
            sculpted_card(tokens)
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .px(px(14.0))
                .py(px(11.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .child(icon("server", 14.0, status_color))
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_primary)
                                        .child(client.label),
                                )
                                .child(pill_chip(status_label, status_color, tokens)),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.5))
                                .text_color(tokens.text_muted)
                                .truncate()
                                .child(client.config_path.clone()),
                        ),
                )
                .child(actions),
        );
    }

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap(px(10.0))
        .child(config_bar)
        .child(clients_list)
        .into_any_element()
}

// =========================================================================
// TAB 2: Live AST + Policy + Redaction Sandbox Tester
// =========================================================================

fn render_sandbox_tester_tab(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let preview = ws
        .core
        .ai_control
        .preview_command(&ws.ai_sandbox_field.value);
    let selected_policy = ws.core.ai_control.selected_policy.clone();
    let hover_wash = tokens.hover_wash();

    let (verdict_color, verdict_icon) = if preview.verdict == "ALLOW" {
        (tokens.status_ok, "check")
    } else if preview.verdict.starts_with("ASK") {
        (tokens.ai_amber, "shield")
    } else if preview.verdict == "DENY" {
        (tokens.status_err, "alert")
    } else {
        (tokens.text_muted, "terminal")
    };

    let mut policy_pills = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0));
    for (idx, pol) in ws.core.ai_control.policies.iter().enumerate() {
        let is_selected = pol.name == selected_policy;
        let pol_name = pol.name.clone();
        policy_pills = policy_pills.child(
            div()
                .id(("ai-sandbox-policy", idx))
                .flex()
                .items_center()
                .h(px(24.0))
                .px(px(9.0))
                .rounded(px(6.0))
                .bg(if is_selected {
                    tokens.tint(tokens.ai_amber, 0.16)
                } else {
                    tokens.tint(tokens.bg_base, 0.55)
                })
                .border_1()
                .border_color(if is_selected {
                    tokens.tint(tokens.ai_amber, 0.45)
                } else {
                    tokens.border_subtle
                })
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .text_color(if is_selected {
                    tokens.ai_amber
                } else {
                    tokens.text_secondary
                })
                .cursor_pointer()
                .hover(move |s| if is_selected { s } else { s.bg(hover_wash) })
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.core.ai_control.selected_policy = pol_name.clone();
                    cx.notify();
                }))
                .child(format!("{} ({})", pol.name, pol.profile)),
        );
    }

    let mut preset_row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0));
    for (idx, (label, cmd)) in SANDBOX_PRESETS.iter().enumerate() {
        let preset_cmd = (*cmd).to_string();
        preset_row = preset_row.child(
            ghost_button(
                ("ai-sandbox-preset", idx),
                *label,
                tokens.text_secondary,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                this.ai_sandbox_field.set_value(preset_cmd.clone());
                this.ai_sandbox_focused = true;
                cx.notify();
            })),
        );
    }

    let synth_state = ws.core.ai_control.synthesis_state();
    let provider_label = ws.core.ai_control.llm_backend_label();
    let synth_card = sculpted_card(tokens)
        .flex()
        .flex_col()
        .p(px(12.0))
        .gap(px(8.0))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(icon("sparkles", 13.0, tokens.ai_amber))
                        .child(section_eyebrow(
                            "NATURAL-LANGUAGE COMMAND SYNTHESIZER",
                            tokens,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(pill_chip(provider_label, tokens.accent_steel, tokens))
                        .child(
                            ghost_button(
                                "ai-synth-config-btn",
                                "Configure Provider",
                                tokens.text_secondary,
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, _window, cx| {
                                    this.sync_llm_form_from_core();
                                    this.core.set_mode(WorkspaceMode::Settings);
                                    cx.notify();
                                },
                            )),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div().flex_1().min_w_0().child(
                        render_text_field(
                            "ai-intent-input",
                            &ws.ai_intent_field,
                            ws.ai_intent_focused,
                            Some("sparkles"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.ai_intent_focused = true;
                            this.ai_sandbox_focused = false;
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
                )
                .child(
                    primary_cta_button(
                        "ai-intent-synth-btn",
                        if synth_state.synth_busy {
                            "Synthesizing…"
                        } else {
                            "Synthesize"
                        },
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.trigger_command_synthesis();
                        cx.notify();
                    })),
                ),
        )
        .when_some(synth_state.latest_synth, |el, res| {
            el.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(tokens.text_secondary)
                            .truncate()
                            .child(res.explanation),
                    )
                    .child(pill_chip(
                        if res.used_llm {
                            format!("LLM · {} redacted", res.redactions_applied)
                        } else {
                            format!("Offline · {} redacted", res.redactions_applied)
                        },
                        tokens.accent_sage,
                        tokens,
                    )),
            )
        });

    let input_card = sculpted_card(tokens)
        .flex()
        .flex_col()
        .p(px(14.0))
        .gap(px(10.0))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(section_eyebrow(
                    "REAL-TIME AST + POLICY + REDACTION SIMULATOR",
                    tokens,
                ))
                .child(policy_pills),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div().flex_1().min_w_0().child(
                        render_text_field(
                            "ai-sandbox-cmd-input",
                            &ws.ai_sandbox_field,
                            ws.ai_sandbox_focused,
                            Some("terminal"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.ai_sandbox_focused = true;
                            this.ai_intent_focused = false;
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
                )
                .child(
                    tinted_button(
                        "ai-sandbox-prefill",
                        "Pre-fill Terminal",
                        tokens.accent_sage,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, window, cx| {
                        let cmd = this.ai_sandbox_field.value.clone();
                        if this.core.prefill_command_safe(&cmd) {
                            this.core.set_mode(WorkspaceMode::Canvas);
                            this.ai_sandbox_focused = false;
                            this.ai_intent_focused = false;
                            this.push_toast_with_level(
                                ToastLevel::Success,
                                "Pre-filled command in active terminal (not auto-executed)",
                            );
                            window.focus(&this.focus_handle, cx);
                        } else {
                            this.push_toast_with_level(
                                ToastLevel::Warning,
                                "No active terminal session or command is empty",
                            );
                        }
                        cx.notify();
                    })),
                )
                .child(
                    ghost_button("ai-sandbox-clear", "Clear", tokens.text_muted, tokens).on_click(
                        cx.listener(|this, _ev, _window, cx| {
                            this.ai_sandbox_field.clear();
                            this.ai_sandbox_focused = true;
                            this.ai_intent_focused = false;
                            cx.notify();
                        }),
                    ),
                ),
        )
        .child(preset_row);

    // Verdict banner
    let verdict_card = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .px(px(16.0))
        .py(px(12.0))
        .rounded(px(11.0))
        .bg(tokens.tint(verdict_color, 0.11))
        .border_1()
        .border_color(tokens.tint(verdict_color, 0.42))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .min_w_0()
                .child(icon(verdict_icon, 18.0, verdict_color))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .min_w_0()
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(13.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(verdict_color)
                                .child(format!("POLICY VERDICT: {}", preview.verdict)),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(tokens.text_secondary)
                                .child(preview.verdict_reason.clone()),
                        ),
                ),
        )
        .child(pill_chip(
            if preview.is_read_only {
                "Read-only AST"
            } else {
                "Mutating / Privileged"
            },
            if preview.is_read_only {
                tokens.status_ok
            } else {
                tokens.ai_amber
            },
            tokens,
        ));

    // Risk tags + AST details + Redactor readout
    let mut tags_row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0));
    if preview.risk_tags.is_empty() {
        tags_row = tags_row.child(pill_chip("none", tokens.text_muted, tokens));
    } else {
        for tag in &preview.risk_tags {
            let color = match tag.as_str() {
                "destructive" | "privilege" | "exfil-risk" => tokens.status_err,
                "write" | "service-change" | "unknown" => tokens.ai_amber,
                _ => tokens.status_ok,
            };
            tags_row = tags_row.child(pill_chip(tag.clone(), color, tokens));
        }
    }

    let mut ast_card = sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .p(px(14.0))
        .gap(px(10.0))
        .child(section_eyebrow("BASH AST ANALYSIS", tokens))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child("Risk Tags"),
                )
                .child(tags_row),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child("Parsed Simple Commands"),
                )
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .bg(tokens.bg_base)
                        .border_1()
                        .border_color(tokens.border_subtle)
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(tokens.text_primary)
                        .child(if preview.parsed_commands.is_empty() {
                            "—".to_string()
                        } else {
                            preview.parsed_commands.join("  |  ")
                        }),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child("Unwrapped Privilege / Execution Wrappers"),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(if preview.wrappers.is_empty() {
                            tokens.text_muted
                        } else {
                            tokens.ai_amber
                        })
                        .child(if preview.wrappers.is_empty() {
                            "None".to_string()
                        } else {
                            preview.wrappers.join(", ")
                        }),
                ),
        );

    if let Some(reason) = preview.unknown_reason {
        ast_card = ast_card.child(
            div()
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(8.0))
                .bg(tokens.tint(tokens.ai_amber, 0.10))
                .border_1()
                .border_color(tokens.tint(tokens.ai_amber, 0.32))
                .text_size(px(11.0))
                .text_color(tokens.ai_amber)
                .child(format!("Opaque shell construct: {reason}")),
        );
    }

    let mut redaction_pills = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0));
    if preview.redactions.is_empty() {
        redaction_pills =
            redaction_pills.child(pill_chip("No secrets matched", tokens.text_muted, tokens));
    } else {
        for (kind, count) in &preview.redactions {
            redaction_pills = redaction_pills.child(pill_chip(
                format!("{kind} ×{count}"),
                tokens.status_ok,
                tokens,
            ));
        }
    }

    let redactor_card = sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .p(px(14.0))
        .gap(px(10.0))
        .child(section_eyebrow("SECRET REDACTOR PREVIEW", tokens))
        .child(
            div()
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(tokens.bg_base)
                .border_1()
                .border_color(tokens.border_subtle)
                .font_family(FONT_MONO)
                .text_size(px(11.0))
                .text_color(tokens.text_primary)
                .child(if preview.redacted_command.is_empty() {
                    "—".to_string()
                } else {
                    preview.redacted_command
                }),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child("Matched Redaction Rules"),
                )
                .child(redaction_pills),
        );

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap(px(10.0))
        .child(synth_card)
        .child(input_card)
        .child(verdict_card)
        .child(
            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_h_0()
                .gap(px(10.0))
                .child(ast_card)
                .child(redactor_card),
        )
        .into_any_element()
}

// =========================================================================
// TAB 3: Signed Ed25519 + SHA-256 Audit Chain Viewer
// =========================================================================

fn render_signed_audit_tab(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let audit = &ws.core.ai_control.audit_summary;
    let chain_color = if audit.ok {
        tokens.status_ok
    } else {
        tokens.status_err
    };

    let chain_title = if audit.ok {
        format!(
            "Ed25519 + SHA-256 Hash Chain Verified · {} entry(ies)",
            audit.entries
        )
    } else if let Some(seq) = audit.first_bad {
        format!("Tamper Alert — Hash/Signature Failure at Entry #{seq}")
    } else {
        "Audit Chain Verification Failed".to_string()
    };

    let chain_sub = audit.error.clone().unwrap_or_else(|| {
        "Every tool call, approval decision, circuit-breaker event, and kill switch is chained and signed locally."
            .to_string()
    });

    let verify_card = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .px(px(16.0))
        .py(px(12.0))
        .rounded(px(11.0))
        .bg(tokens.tint(chain_color, 0.10))
        .border_1()
        .border_color(tokens.tint(chain_color, 0.38))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .min_w_0()
                .child(icon(
                    if audit.ok { "lock" } else { "alert" },
                    18.0,
                    chain_color,
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(chain_color)
                                .child(chain_title),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(tokens.text_secondary)
                                .truncate()
                                .child(chain_sub),
                        ),
                ),
        )
        .child(
            ghost_button(
                "ai-audit-reverify",
                "Re-verify Chain",
                tokens.text_primary,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, _window, cx| {
                let ws_name = this.core.active_workspace.clone();
                this.core.ai_control.refresh_policies_and_audit(&ws_name);
                let ok = this.core.ai_control.audit_summary.ok;
                let entries = this.core.ai_control.audit_summary.entries;
                this.push_toast_with_level(
                    if ok {
                        ToastLevel::Success
                    } else {
                        ToastLevel::Error
                    },
                    if ok {
                        format!("Verified {entries} signed audit entries")
                    } else {
                        "Audit chain verification reported an integrity error".to_string()
                    },
                );
                cx.notify();
            })),
        );

    let body = if ws.core.ai_control.audit_entries.is_empty() {
        sculpted_card(tokens)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .p(px(28.0))
            .gap(px(8.0))
            .child(icon("lock", 22.0, tokens.text_muted))
            .child(
                div()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens.text_primary)
                    .child("No Signed AI Audit Entries Yet"),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(tokens.text_secondary)
                    .child(
                        "Events appear here automatically once an MCP client runs commands in this workspace.",
                    ),
            )
            .into_any_element()
    } else {
        let mut list = div()
            .id("ai-audit-entries-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(px(10.0))
            .gap(px(6.0))
            .overflow_y_scroll();

        for (idx, line) in ws.core.ai_control.audit_entries.iter().enumerate() {
            let accent = match line.severity {
                "ok" => tokens.status_ok,
                "warn" => tokens.ai_amber,
                "err" => tokens.status_err,
                _ => tokens.accent_steel,
            };
            list = list.child(
                div()
                    .id(("ai-audit-row", idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(8.0))
                    .bg(tokens.tint(tokens.bg_base, 0.52))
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
                                    .child(format!("#{} · {}", line.seq, line.ts)),
                            )
                            .child(pill_chip(line.kind.clone(), accent, tokens))
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(11.0))
                                    .text_color(tokens.text_primary)
                                    .truncate()
                                    .child(line.summary.clone()),
                            ),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(10.0))
                            .text_color(tokens.text_muted)
                            .whitespace_nowrap()
                            .flex_shrink_0()
                            .child(format!("sha256:{}", line.hash_prefix)),
                    ),
            );
        }

        sculpted_card(tokens)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(list)
            .into_any_element()
    };

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap(px(10.0))
        .child(verify_card)
        .child(body)
        .into_any_element()
}
