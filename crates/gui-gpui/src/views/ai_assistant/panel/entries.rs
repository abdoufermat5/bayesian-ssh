//! Conversation entry renderers (user prompt, assistant markdown reply, command step, notices).

use bssh_gui_core::ai_control::{AgentEntryKind, CommandStepStatus};
use gpui::{AnyElement, ClipboardItem, Context, FontWeight, div, prelude::*, px};
use uuid::Uuid;

use crate::app::BsshWorkspace;
use crate::components::badges::{pill_chip, risk_badge, status_dot};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_entry(
    ws: &BsshWorkspace,
    idx: usize,
    entry_id: Uuid,
    entry: &AgentEntryKind,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    match entry {
        AgentEntryKind::UserPrompt { text, .. } => div()
            .flex()
            .justify_end()
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .child(
                div()
                    .max_w(px((ws.splits.ai_panel_width * 0.86).clamp(220.0, 680.0)))
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(9.0))
                    .bg(tokens.bg_elevated)
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .text_size(px(11.5))
                    .line_height(px(16.5))
                    .text_color(tokens.text_primary)
                    .child(text.clone()),
            )
            .into_any_element(),
        AgentEntryKind::AssistantText {
            text,
            reasoning,
            streaming,
            offline,
        } => {
            let expanded = ws.ai_assistant.expanded_reasoning.contains(&entry_id);
            let copy_all = text.clone();
            let hover_wash = tokens.hover_wash();
            let mut card = div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .gap(px(6.0))
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(9.0))
                .bg(tokens.tint(tokens.bg_base, 0.55))
                .border_1()
                .border_color(tokens.border_subtle);

            if *offline || *streaming || !text.trim().is_empty() {
                card = card.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .w_full()
                        .min_w_0()
                        .gap(px(5.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .when(*offline, |el| {
                                    el.child(pill_chip(
                                        "Mode hors-ligne",
                                        tokens.text_muted,
                                        tokens,
                                    ))
                                })
                                .when(*streaming, |el| {
                                    el.child(pill_chip("Streaming…", tokens.ai_amber, tokens))
                                }),
                        )
                        .when(!*streaming && !text.trim().is_empty(), |el| {
                            el.child(
                                div()
                                    .id(("ai-msg-copy", idx))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(3.0))
                                    .px(px(5.5))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .text_size(px(9.5))
                                    .text_color(tokens.text_muted)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(hover_wash))
                                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_all.clone(),
                                        ));
                                        this.push_toast("Copied assistant reply");
                                        cx.notify();
                                    }))
                                    .child(icon("copy", 10.0, tokens.text_muted))
                                    .child("Copy"),
                            )
                        }),
                );
            }

            if !reasoning.trim().is_empty() {
                let reason_text = reasoning;
                let hover_wash = tokens.hover_wash();
                card = card.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_shrink_0()
                        .w_full()
                        .min_w_0()
                        .gap(px(4.0))
                        .rounded(px(6.0))
                        .bg(tokens.tint(tokens.text_primary, 0.03))
                        .border_1()
                        .border_color(tokens.border_subtle)
                        .child(
                            div()
                                .id(("ai-reasoning-toggle", idx))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .px(px(7.0))
                                .py(px(4.0))
                                .text_size(px(10.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tokens.text_muted)
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_wash))
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
                                    if !this.ai_assistant.expanded_reasoning.remove(&entry_id) {
                                        this.ai_assistant.expanded_reasoning.insert(entry_id);
                                    }
                                    cx.notify();
                                }))
                                .child(icon("chevron-right", 10.5, tokens.text_muted))
                                .child(if expanded {
                                    "Hide reasoning"
                                } else {
                                    "Show reasoning"
                                }),
                        )
                        .when(expanded, |el| {
                            el.child(div().px(px(8.0)).pb(px(6.0)).child(
                                super::super::markdown::render_markdown(
                                    reason_text,
                                    idx.saturating_add(500_000),
                                    10.5,
                                    true,
                                    tokens,
                                    cx,
                                ),
                            ))
                        }),
                );
            }

            card.child(super::super::markdown::render_markdown(
                text, idx, 11.5, false, tokens, cx,
            ))
            .into_any_element()
        }
        AgentEntryKind::CommandStep {
            command,
            status,
            exit_code,
            output_tail,
            risk_tags,
            risk_level,
        } => {
            let expanded = ws.ai_assistant.expanded_steps.contains(&entry_id);
            let (dot_color, status_label) = match status {
                CommandStepStatus::Running => (tokens.ai_amber, "Running"),
                CommandStepStatus::Completed => (tokens.status_ok, "OK"),
                CommandStepStatus::Failed => (tokens.status_err, "Failed"),
                CommandStepStatus::WaitingApproval => (tokens.ai_amber, "Approval"),
                CommandStepStatus::Blocked => (tokens.status_err, "Blocked"),
                CommandStepStatus::Cancelled => (tokens.text_muted, "Cancelled"),
                CommandStepStatus::Paused => (tokens.ai_amber, "Paused"),
                CommandStepStatus::InteractiveWait => (tokens.accent_steel, "Input"),
            };
            let hover_wash = tokens.hover_wash();

            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .rounded(px(8.0))
                .bg(tokens.bg_base)
                .border_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .id(("ai-step-toggle", idx))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .gap(px(6.0))
                        .px(px(9.0))
                        .py(px(6.0))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_wash))
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            if !this.ai_assistant.expanded_steps.remove(&entry_id) {
                                this.ai_assistant.expanded_steps.insert(entry_id);
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .min_w_0()
                                .flex_1()
                                .overflow_hidden()
                                .child(status_dot(dot_color, 5.5))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .font_family(FONT_MONO)
                                        .text_size(px(10.5))
                                        .text_color(tokens.text_primary)
                                        .truncate()
                                        .child(command.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(4.0))
                                .flex_shrink_0()
                                .when_some(*exit_code, |el, code| {
                                    el.child(pill_chip(
                                        format!("exit {code}"),
                                        if code == 0 {
                                            tokens.status_ok
                                        } else {
                                            tokens.status_err
                                        },
                                        tokens,
                                    ))
                                })
                                .child(risk_badge(risk_level, tokens))
                                .child(pill_chip(status_label, dot_color, tokens)),
                        ),
                )
                .when(expanded, |el| {
                    let preview = truncate_tail(output_tail, 18);
                    let copy_out =
                        bayesian_ssh::services::ai::synthesis::strip_ansi_escapes(output_tail);
                    el.child(
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .min_w_0()
                            .gap(px(5.0))
                            .px(px(9.0))
                            .pb(px(8.0))
                            .border_t_1()
                            .border_color(tokens.border_subtle)
                            .pt(px(6.0))
                            .when(!risk_tags.is_empty(), |inner| {
                                inner.child(
                                    div().flex().flex_row().flex_wrap().gap(px(4.0)).children(
                                        risk_tags
                                            .iter()
                                            .map(|t| pill_chip(t.clone(), tokens.ai_amber, tokens)),
                                    ),
                                )
                            })
                            .when(!preview.is_empty(), |inner| {
                                let clean_preview =
                                    bayesian_ssh::services::ai::synthesis::strip_ansi_escapes(
                                        &preview,
                                    );
                                inner
                                    .child(
                                        div().flex().flex_row().justify_end().w_full().child(
                                            div()
                                                .id(("ai-step-copy-out", idx))
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .gap(px(3.0))
                                                .px(px(5.5))
                                                .py(px(1.5))
                                                .rounded(px(4.0))
                                                .text_size(px(9.0))
                                                .text_color(tokens.text_muted)
                                                .cursor_pointer()
                                                .hover(move |s| s.bg(hover_wash))
                                                .on_click(cx.listener(
                                                    move |this, _ev, _window, cx| {
                                                        cx.write_to_clipboard(
                                                            ClipboardItem::new_string(
                                                                copy_out.clone(),
                                                            ),
                                                        );
                                                        this.push_toast("Copied step output");
                                                        cx.notify();
                                                    },
                                                ))
                                                .child(icon("copy", 9.5, tokens.text_muted))
                                                .child("Copy output"),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .id(("ai-step-out", idx))
                                            .w_full()
                                            .min_w_0()
                                            .overflow_x_scroll()
                                            .px(px(8.0))
                                            .py(px(6.0))
                                            .rounded(px(6.0))
                                            .bg(tokens.bg_surface)
                                            .border_1()
                                            .border_color(tokens.border_subtle)
                                            .font_family(FONT_MONO)
                                            .text_size(px(10.0))
                                            .line_height(px(14.5))
                                            .text_color(tokens.text_secondary)
                                            .whitespace_nowrap()
                                            .child(clean_preview),
                                    )
                            }),
                    )
                })
                .into_any_element()
        }
        AgentEntryKind::Notice { text, is_warning } => {
            let fg = if *is_warning {
                tokens.ai_amber
            } else {
                tokens.text_muted
            };
            div()
                .flex()
                .flex_row()
                .flex_shrink_0()
                .items_center()
                .w_full()
                .min_w_0()
                .gap(px(6.0))
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .bg(tokens.tint(fg, 0.08))
                .border_1()
                .border_color(tokens.tint(fg, 0.22))
                .text_size(px(10.5))
                .text_color(fg)
                .child(div().flex_shrink_0().child(icon(
                    if *is_warning { "alert" } else { "shield" },
                    11.5,
                    fg,
                )))
                .child(div().min_w_0().flex_1().child(text.clone()))
                .into_any_element()
        }
    }
}

fn truncate_tail(text: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= max_lines {
        return text.trim().to_string();
    }
    let skipped = lines.len() - max_lines;
    format!(
        "… ({skipped} earlier lines)\n{}",
        lines[skipped..].join("\n")
    )
}
