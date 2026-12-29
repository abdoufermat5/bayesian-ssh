//! Floating AI error diagnosis card overlay for `BsshWorkspace`.

use bssh_gui_core::ai_control::QuickAiAction;
use bssh_gui_core::app_core::AppCore;
use bssh_gui_core::events::ToastLevel;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::app::helpers::extract_inline_command;
use crate::components::badges::{
    ghost_button, pill_chip, risk_badge, section_eyebrow, tinted_button,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, shadow_island};

impl BsshWorkspace {
    pub(super) fn render_diagnosis_card(
        &self,
        tokens: &PaletteTokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let diag = self.last_diagnosis.as_ref()?;
        let analyzed = diag.suggested_fix.as_deref().map(|fix| {
            let cmd = extract_inline_command(fix);
            let sanitized = AppCore::sanitize_shell_prefill(&cmd);
            let preview = self.core.ai_control.preview_command(&sanitized);
            (sanitized, preview)
        });
        let badge_risk = analyzed
            .as_ref()
            .map(|(_, preview)| {
                let verdict = preview.verdict.to_ascii_lowercase();
                if verdict.contains("deny")
                    || verdict.contains("block")
                    || preview.risk_tags.iter().any(|t| {
                        let l = t.to_ascii_lowercase();
                        l.contains("destruct") || l.contains("crit") || l.contains("high")
                    })
                {
                    "high"
                } else if !preview.is_read_only || verdict.contains("ask") {
                    "medium"
                } else {
                    "safe"
                }
            })
            .unwrap_or(diag.risk_level.as_str());
        let is_high_risk = badge_risk == "high";

        let root_cause_for_panel = diag.root_cause.clone();
        let explanation_for_panel = diag.explanation.clone();
        let fix_for_panel = diag.suggested_fix.clone();

        let mut card = div()
            .id("workspace-diagnosis-card")
            .occlude()
            .absolute()
            .bottom(px(46.0))
            .left(px(20.0))
            .w(px(440.0))
            .flex()
            .flex_col()
            .p(px(14.0))
            .gap(px(8.0))
            .rounded(px(12.0))
            .bg(tokens.bg_elevated)
            .border_1()
            .border_color(if is_high_risk {
                tokens.tint(tokens.status_err, 0.48)
            } else {
                tokens.tint(tokens.ai_amber, 0.42)
            })
            .shadow(shadow_island())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(section_eyebrow("AI ERROR DIAGNOSIS", tokens))
                            .child(risk_badge(badge_risk, tokens))
                            .child(pill_chip(
                                if diag.used_llm { "LLM" } else { "Offline" },
                                if diag.used_llm {
                                    tokens.ai_amber
                                } else {
                                    tokens.text_muted
                                },
                                tokens,
                            ))
                            .when(
                                self.core.ai_control.synthesis_state().diagnosis_busy,
                                |el| el.child(pill_chip("LLM analyzing…", tokens.ai_amber, tokens)),
                            ),
                    )
                    .child(
                        ghost_button(
                            "diagnosis-dismiss-btn",
                            "Dismiss",
                            tokens.text_secondary,
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.last_diagnosis = None;
                            this.core.ai_control.clear_diagnosis();
                            cx.notify();
                        })),
                    ),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens.text_primary)
                    .child(diag.root_cause.clone()),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(tokens.text_secondary)
                    .child(diag.explanation.clone()),
            );

        if let Some(ref fix) = diag.suggested_fix
            && let Some((sanitized_cmd, preview)) = analyzed
        {
            let verdict_upper = preview.verdict.to_ascii_uppercase();
            let prefill_label = if is_high_risk {
                "Pre-fill (Review)"
            } else {
                "Pre-fill Fix"
            };
            let prefill_fg = if is_high_risk {
                tokens.status_err
            } else {
                tokens.ai_amber
            };
            card = card
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(8.0))
                        .bg(tokens.bg_base)
                        .border_1()
                        .border_color(tokens.border_subtle)
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.5))
                                .text_color(tokens.text_primary)
                                .child(fix.clone()),
                        )
                        .when(!preview.risk_tags.is_empty(), |el| {
                            el.child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(5.0))
                                    .child(pill_chip(
                                        format!("Policy: {verdict_upper}"),
                                        if is_high_risk {
                                            tokens.status_err
                                        } else {
                                            tokens.text_muted
                                        },
                                        tokens,
                                    ))
                                    .children(preview.risk_tags.iter().map(|tag| {
                                        pill_chip(tag.clone(), tokens.ai_amber, tokens)
                                    })),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(pill_chip(
                            format!("{} secrets redacted", diag.redactions_applied),
                            tokens.status_ok,
                            tokens,
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    tinted_button(
                                        "diagnosis-open-assistant",
                                        "Open in Assistant",
                                        tokens.accent_sage,
                                        tokens,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _ev, window, cx| {
                                            let mut prompt = format!(
                                                "Fix this error: {root_cause_for_panel}\n{explanation_for_panel}"
                                            );
                                            if let Some(ref f) = fix_for_panel {
                                                prompt.push_str(&format!("\nSuggested fix: {f}"));
                                            }
                                            this.last_diagnosis = None;
                                            this.core.ai_control.clear_diagnosis();
                                            this.open_ai_assistant_with_prompt(
                                                prompt,
                                                QuickAiAction::FixLastError,
                                                window,
                                                cx,
                                            );
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    ghost_button(
                                        "diagnosis-prefill-fix",
                                        prefill_label,
                                        prefill_fg,
                                        tokens,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _ev, window, cx| {
                                            if sanitized_cmd.is_empty() {
                                                this.push_toast_with_level(
                                                    ToastLevel::Warning,
                                                    "No safe single-line command to pre-fill",
                                                );
                                                cx.notify();
                                                return;
                                            }
                                            if this.core.prefill_command_safe(&sanitized_cmd) {
                                                this.last_diagnosis = None;
                                                this.core.ai_control.clear_diagnosis();
                                                this.push_toast(
                                                    "Pre-filled sanitized fix (not auto-executed)",
                                                );
                                                window.focus(&this.focus_handle, cx);
                                            } else {
                                                this.push_toast_with_level(
                                                    ToastLevel::Warning,
                                                    "No active terminal session to pre-fill",
                                                );
                                            }
                                            cx.notify();
                                        },
                                    )),
                                ),
                        ),
                );
        } else {
            card = card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(pill_chip(
                        format!("{} secrets redacted", diag.redactions_applied),
                        tokens.status_ok,
                        tokens,
                    ))
                    .child(
                        tinted_button(
                            "diagnosis-open-assistant",
                            "Open in Assistant",
                            tokens.accent_sage,
                            tokens,
                        )
                        .on_click(cx.listener(move |this, _ev, window, cx| {
                            let prompt = format!(
                                "Investigate this error: {root_cause_for_panel}\n{explanation_for_panel}"
                            );
                            this.last_diagnosis = None;
                            this.core.ai_control.clear_diagnosis();
                            this.open_ai_assistant_with_prompt(
                                prompt,
                                QuickAiAction::FixLastError,
                                window,
                                cx,
                            );
                            cx.notify();
                        })),
                    ),
            );
        }

        Some(card.into_any_element())
    }
}
