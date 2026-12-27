//! Tab 2 (`Sandbox Tester`): NL synthesizer, command input, presets, and policy verdict card.

use bssh_gui_core::events::{ToastLevel, WorkspaceMode};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::sandbox_analysis::render_sandbox_analysis_cards;
use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, primary_cta_button, sculpted_card, section_eyebrow, tinted_button,
};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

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

pub(super) fn render_sandbox_tester_tab(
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

    let (ast_card, redactor_card) = render_sandbox_analysis_cards(preview, tokens);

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
