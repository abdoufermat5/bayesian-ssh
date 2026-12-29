//! Block-level Markdown renderers (code blocks, tables, inline `StyledText`).

use bssh_gui_core::app_core::AppCore;
use bssh_gui_core::events::ToastLevel;
use gpui::{
    AnyElement, ClipboardItem, Context, FontStyle, FontWeight, HighlightStyle, SharedString,
    StrikethroughStyle, StyledText, UnderlineStyle, div, prelude::*, px,
};

use super::parser::{InlineKind, parse_inline_markdown};
use crate::app::BsshWorkspace;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

fn is_shell_lang(lang: &str) -> bool {
    let lower = lang.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "" | "sh" | "bash" | "zsh" | "shell" | "console" | "fish"
    )
}

pub(super) fn render_code_block(
    code_id: usize,
    lang: &str,
    code: &str,
    unclosed: bool,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let copy_text = code.to_string();
    let insert_text = code.to_string();
    let shell_like = is_shell_lang(lang);
    let display_lang = if lang.trim().is_empty() {
        "text"
    } else {
        lang.trim()
    };
    let hover_wash = tokens.hover_wash();

    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .rounded(px(8.0))
        .bg(tokens.bg_base)
        .border_1()
        .border_color(tokens.border_subtle)
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .px(px(9.0))
                .py(px(4.5))
                .bg(tokens.tint(tokens.text_primary, 0.03))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(9.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tokens.text_muted)
                                .child(display_lang.to_string()),
                        )
                        .when(unclosed, |el| {
                            el.child(
                                div()
                                    .text_size(px(9.0))
                                    .text_color(tokens.ai_amber)
                                    .child("…"),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .when(shell_like && !code.trim().is_empty(), |el| {
                            el.child(
                                div()
                                    .id(("ai-code-insert", code_id))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(3.5))
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .text_size(px(9.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(tokens.ai_amber)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(hover_wash))
                                    .on_click(cx.listener(move |this, _ev, window, cx| {
                                        let safe = AppCore::sanitize_shell_prefill(&insert_text);
                                        if let Some(sid) = this.core.active_session_id()
                                            && !safe.is_empty()
                                            && this.core.prefill_command_to_session(sid, &safe)
                                        {
                                            this.push_toast("Inserted command into prompt");
                                            window.focus(&this.focus_handle, cx);
                                        } else {
                                            this.push_toast_with_level(
                                                ToastLevel::Warning,
                                                "No active terminal session to insert into",
                                            );
                                        }
                                        cx.notify();
                                    }))
                                    .child(icon("terminal", 10.0, tokens.ai_amber))
                                    .child("Insérer"),
                            )
                        })
                        .child(
                            div()
                                .id(("ai-code-copy", code_id))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(3.5))
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .text_size(px(9.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tokens.text_secondary)
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_wash))
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_text.clone(),
                                    ));
                                    this.push_toast("Copied code block");
                                    cx.notify();
                                }))
                                .child(icon("copy", 10.0, tokens.text_secondary))
                                .child("Copy"),
                        ),
                ),
        )
        .child(
            div()
                .id(("ai-code-scroll", code_id))
                .w_full()
                .min_w_0()
                .overflow_x_scroll()
                .px(px(10.0))
                .py(px(8.0))
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .line_height(px(15.5))
                .text_color(tokens.text_primary)
                .whitespace_nowrap()
                .child(code.to_string()),
        )
        .into_any_element()
}

pub(super) fn render_table(
    table_id: usize,
    headers: &[String],
    rows: &[Vec<String>],
    base_size: f32,
    tokens: &PaletteTokens,
) -> AnyElement {
    let mut table = div()
        .flex()
        .flex_col()
        .min_w_full()
        .rounded(px(7.0))
        .border_1()
        .border_color(tokens.border_subtle)
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_row()
                .w_full()
                .bg(tokens.tint(tokens.text_primary, 0.04))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .children(headers.iter().map(|h| {
                    div()
                        .flex_1()
                        .min_w(px(72.0))
                        .px(px(8.0))
                        .py(px(5.0))
                        .text_size(px(base_size - 1.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child(build_styled_text(h, tokens))
                })),
        );

    for (r_idx, row) in rows.iter().enumerate() {
        let is_last = r_idx + 1 == rows.len();
        table = table.child(
            div()
                .flex()
                .flex_row()
                .w_full()
                .when(!is_last, |el| {
                    el.border_b_1().border_color(tokens.border_subtle)
                })
                .children((0..headers.len()).map(|c_idx| {
                    let cell = row.get(c_idx).map(String::as_str).unwrap_or("");
                    div()
                        .flex_1()
                        .min_w(px(72.0))
                        .px(px(8.0))
                        .py(px(4.5))
                        .text_size(px(base_size - 1.0))
                        .text_color(tokens.text_secondary)
                        .child(build_styled_text(cell, tokens))
                })),
        );
    }

    div()
        .id(("ai-md-table", table_id))
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .overflow_x_scroll()
        .child(table)
        .into_any_element()
}

pub(super) fn build_styled_text(input: &str, tokens: &PaletteTokens) -> StyledText {
    let (plain, spans) = parse_inline_markdown(input);
    let highlights = spans.into_iter().map(|span| {
        let style = match span.kind {
            InlineKind::Bold => HighlightStyle {
                font_weight: Some(FontWeight::SEMIBOLD),
                color: Some(tokens.text_primary.into()),
                ..Default::default()
            },
            InlineKind::Italic => HighlightStyle {
                font_style: Some(FontStyle::Italic),
                ..Default::default()
            },
            InlineKind::Code => HighlightStyle {
                color: Some(tokens.ai_amber.into()),
                background_color: Some(tokens.tint(tokens.ai_amber, 0.13).into()),
                font_weight: Some(FontWeight::MEDIUM),
                ..Default::default()
            },
            InlineKind::Strike => HighlightStyle {
                strikethrough: Some(StrikethroughStyle {
                    thickness: px(1.0),
                    color: Some(tokens.text_muted.into()),
                }),
                color: Some(tokens.text_muted.into()),
                ..Default::default()
            },
            InlineKind::Link => HighlightStyle {
                color: Some(tokens.accent_steel.into()),
                underline: Some(UnderlineStyle {
                    thickness: px(1.0),
                    color: Some(tokens.tint(tokens.accent_steel, 0.55).into()),
                    wavy: false,
                }),
                ..Default::default()
            },
        };
        (span.range, style)
    });
    StyledText::new(SharedString::from(plain)).with_highlights(highlights)
}
