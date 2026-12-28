//! Floating AI error diagnosis card overlay for `BsshWorkspace`.

use bssh_gui_core::events::ToastLevel;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::app::helpers::extract_inline_command;
use crate::components::badges::{ghost_button, pill_chip, risk_badge, section_eyebrow};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, shadow_island};

impl BsshWorkspace {
    pub(super) fn render_diagnosis_card(
        &self,
        tokens: &PaletteTokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let diag = self.last_diagnosis.as_ref()?;
        let mut card = div()
            .id("workspace-diagnosis-card")
            .occlude()
            .absolute()
            .bottom(px(46.0))
            .left(px(20.0))
            .w(px(400.0))
            .flex()
            .flex_col()
            .p(px(14.0))
            .gap(px(8.0))
            .rounded(px(12.0))
            .bg(tokens.bg_elevated)
            .border_1()
            .border_color(tokens.tint(tokens.ai_amber, 0.42))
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
                            .child(risk_badge(&diag.risk_level, tokens))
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

        if let Some(ref fix) = diag.suggested_fix {
            let fix_cmd = extract_inline_command(fix);
            card = card
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(8.0))
                        .bg(tokens.bg_base)
                        .border_1()
                        .border_color(tokens.border_subtle)
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .text_color(tokens.text_primary)
                        .child(fix.clone()),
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
                            ghost_button(
                                "diagnosis-prefill-fix",
                                "Pre-fill Fix",
                                tokens.ai_amber,
                                tokens,
                            )
                            .on_click(cx.listener(
                                move |this, _ev, window, cx| {
                                    if this.core.prefill_command_safe(&fix_cmd) {
                                        this.last_diagnosis = None;
                                        this.core.ai_control.clear_diagnosis();
                                        this.push_toast(
                                            "Pre-filled suggested fix (not auto-executed)",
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
                );
        } else {
            card = card.child(div().flex().flex_row().items_center().child(pill_chip(
                format!("{} secrets redacted", diag.redactions_applied),
                tokens.status_ok,
                tokens,
            )));
        }

        Some(card.into_any_element())
    }
}
