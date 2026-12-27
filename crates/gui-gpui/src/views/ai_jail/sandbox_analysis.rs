//! Bash AST analysis and secret-redactor breakdown cards for the Sandbox Tester tab.

use bssh_gui_core::ai_control::CommandSandboxPreview;
use gpui::{AnyElement, div, prelude::*, px};

use crate::components::badges::{pill_chip, sculpted_card, section_eyebrow};
use crate::theme_bridge::{FONT_MONO, PaletteTokens};

pub(super) fn render_sandbox_analysis_cards(
    preview: CommandSandboxPreview,
    tokens: &PaletteTokens,
) -> (AnyElement, AnyElement) {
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

    (
        ast_card.into_any_element(),
        redactor_card.into_any_element(),
    )
}
