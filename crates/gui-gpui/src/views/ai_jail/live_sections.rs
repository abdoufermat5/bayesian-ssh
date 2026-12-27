//! Connected MCP agent runs and live agent handoffs sections for Tab 0 (`Live Gate & Runs`).

use bssh_gui_core::ai_control::LiveAiSnapshot;
use bssh_gui_core::events::ToastLevel;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, primary_cta_button, section_eyebrow, status_dot, tinted_button,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens};

pub(super) fn render_runs_section(
    snapshot: &LiveAiSnapshot,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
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
                                    match this.core.ai_control.resume_live_run(sock_resume.clone())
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
                            tinted_button(("ai-run-stop", idx), "Kill", tokens.status_err, tokens)
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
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
                                })),
                        ),
                ),
        );
    }

    runs_section.into_any_element()
}

pub(super) fn render_handoffs_section(
    snapshot: &LiveAiSnapshot,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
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
                            primary_cta_button(("ai-handoff-open", idx), "Open & Pre-fill", tokens)
                                .on_click(cx.listener(move |this, _ev, window, cx| {
                                    match this.core.accept_ai_handoff(&h_accept) {
                                        Ok(msg) => {
                                            this.push_toast_with_level(ToastLevel::Success, msg);
                                            window.focus(&this.focus_handle, cx);
                                        }
                                        Err(err) => this.push_toast_with_level(
                                            ToastLevel::Error,
                                            format!("Handoff failed: {err}"),
                                        ),
                                    }
                                    cx.notify();
                                })),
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

    handoffs_section.into_any_element()
}
