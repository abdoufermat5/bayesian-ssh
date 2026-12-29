//! Streaming-safe Markdown renderer for the GPUI AI Assistant panel.
//!
//! Parses headings, fenced code blocks (with language header, Copy, and shell Insert buttons),
//! ordered/unordered lists, blockquotes, horizontal rules, tables, and inline spans (`**bold**`,
//! `*italic*`, `` `code` ``, `~~strike~~`, `[label](url)`) using GPUI's native `StyledText`
//! wrapping layout.

use std::ops::Range;

use bssh_gui_core::app_core::AppCore;
use bssh_gui_core::events::ToastLevel;
use gpui::{
    AnyElement, ClipboardItem, Context, FontStyle, FontWeight, HighlightStyle, SharedString,
    StrikethroughStyle, StyledText, UnderlineStyle, div, prelude::*, px,
};

use crate::app::BsshWorkspace;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

#[derive(Debug, Clone, PartialEq, Eq)]
enum MdBlock {
    Heading {
        level: u8,
        text: String,
    },
    Paragraph(String),
    CodeBlock {
        lang: String,
        code: String,
        unclosed: bool,
    },
    BulletItem {
        depth: usize,
        text: String,
    },
    NumberedItem {
        depth: usize,
        marker: String,
        text: String,
    },
    Blockquote(String),
    HorizontalRule,
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InlineKind {
    Bold,
    Italic,
    Code,
    Strike,
    Link,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct InlineSpan {
    range: Range<usize>,
    kind: InlineKind,
}

/// Renders Markdown content cleanly inside the AI Assistant panel.
pub(super) fn render_markdown(
    content: &str,
    entry_idx: usize,
    base_size: f32,
    muted: bool,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let blocks = parse_markdown_blocks(content);
    let mut col = div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .gap(px(6.0));
    let mut code_counter: usize = 0;

    for (b_idx, block) in blocks.into_iter().enumerate() {
        match block {
            MdBlock::Heading { level, text } => {
                let (size, weight, top_pad) = match level {
                    1 => (base_size + 3.0, FontWeight::BOLD, 6.0),
                    2 => (base_size + 2.0, FontWeight::SEMIBOLD, 5.0),
                    3 => (base_size + 1.0, FontWeight::SEMIBOLD, 3.0),
                    _ => (base_size, FontWeight::SEMIBOLD, 2.0),
                };
                let color = if muted {
                    tokens.text_secondary
                } else {
                    tokens.text_primary
                };
                col = col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .pt(px(if b_idx == 0 { 0.0 } else { top_pad }))
                        .text_size(px(size))
                        .font_weight(weight)
                        .text_color(color)
                        .line_height(px(size * 1.38))
                        .child(build_styled_text(&text, tokens)),
                );
            }
            MdBlock::Paragraph(text) => {
                let color = if muted {
                    tokens.text_muted
                } else {
                    tokens.text_primary
                };
                col = col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(px(base_size))
                        .text_color(color)
                        .line_height(px(base_size * 1.48))
                        .child(build_styled_text(&text, tokens)),
                );
            }
            MdBlock::BulletItem { depth, text } => {
                let indent = (depth.min(4) as f32) * 12.0;
                let color = if muted {
                    tokens.text_muted
                } else {
                    tokens.text_primary
                };
                let bullet = if depth == 0 { "•" } else { "◦" };
                col = col.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_start()
                        .w_full()
                        .min_w_0()
                        .pl(px(indent))
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex_shrink_0()
                                .w(px(10.0))
                                .text_size(px(base_size))
                                .line_height(px(base_size * 1.46))
                                .text_color(tokens.ai_amber)
                                .child(bullet),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(base_size))
                                .line_height(px(base_size * 1.46))
                                .text_color(color)
                                .child(build_styled_text(&text, tokens)),
                        ),
                );
            }
            MdBlock::NumberedItem {
                depth,
                marker,
                text,
            } => {
                let indent = (depth.min(4) as f32) * 12.0;
                let color = if muted {
                    tokens.text_muted
                } else {
                    tokens.text_primary
                };
                col = col.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_start()
                        .w_full()
                        .min_w_0()
                        .pl(px(indent))
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex_shrink_0()
                                .min_w(px(16.0))
                                .font_family(FONT_MONO)
                                .text_size(px(base_size - 0.5))
                                .line_height(px(base_size * 1.46))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tokens.ai_amber)
                                .child(marker),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(base_size))
                                .line_height(px(base_size * 1.46))
                                .text_color(color)
                                .child(build_styled_text(&text, tokens)),
                        ),
                );
            }
            MdBlock::Blockquote(text) => {
                col = col.child(
                    div()
                        .flex()
                        .flex_row()
                        .w_full()
                        .min_w_0()
                        .pl(px(10.0))
                        .py(px(3.0))
                        .border_l_2()
                        .border_color(tokens.tint(tokens.ai_amber, 0.55))
                        .bg(tokens.tint(tokens.ai_amber, 0.05))
                        .rounded_r(px(4.0))
                        .text_size(px(base_size - 0.25))
                        .line_height(px(base_size * 1.44))
                        .text_color(tokens.text_secondary)
                        .child(build_styled_text(&text, tokens)),
                );
            }
            MdBlock::HorizontalRule => {
                col = col.child(
                    div()
                        .w_full()
                        .h(px(1.0))
                        .my(px(2.0))
                        .bg(tokens.border_subtle),
                );
            }
            MdBlock::CodeBlock {
                lang,
                code,
                unclosed,
            } => {
                let code_id = entry_idx.saturating_mul(1000) + code_counter;
                code_counter += 1;
                col = col.child(render_code_block(
                    code_id, &lang, &code, unclosed, tokens, cx,
                ));
            }
            MdBlock::Table { headers, rows } => {
                col = col.child(render_table(
                    entry_idx.saturating_mul(1000) + b_idx,
                    &headers,
                    &rows,
                    base_size,
                    tokens,
                ));
            }
        }
    }

    col.into_any_element()
}

fn is_shell_lang(lang: &str) -> bool {
    let lower = lang.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "" | "sh" | "bash" | "zsh" | "shell" | "console" | "fish"
    )
}

fn render_code_block(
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

fn render_table(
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

fn build_styled_text(input: &str, tokens: &PaletteTokens) -> StyledText {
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

fn parse_markdown_blocks(input: &str) -> Vec<MdBlock> {
    let lines: Vec<&str> = input.lines().collect();
    let mut blocks = Vec::new();
    let mut i = 0;
    let mut para_buf: Vec<&str> = Vec::new();

    let flush_para = |buf: &mut Vec<&str>, out: &mut Vec<MdBlock>| {
        if !buf.is_empty() {
            let text = buf.join("\n");
            if !text.trim().is_empty() {
                out.push(MdBlock::Paragraph(text));
            }
            buf.clear();
        }
    };

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        // Fenced code block (supports unclosed fences while streaming).
        if let Some(fence_rest) = trimmed
            .strip_prefix("```")
            .or_else(|| trimmed.strip_prefix("~~~"))
        {
            flush_para(&mut para_buf, &mut blocks);
            let marker = if trimmed.starts_with("~~~") {
                "~~~"
            } else {
                "```"
            };
            let lang = fence_rest.trim().to_string();
            let mut code_lines = Vec::new();
            let mut closed = false;
            i += 1;
            while i < lines.len() {
                if lines[i].trim().starts_with(marker) {
                    closed = true;
                    i += 1;
                    break;
                }
                code_lines.push(lines[i]);
                i += 1;
            }
            blocks.push(MdBlock::CodeBlock {
                lang,
                code: code_lines.join("\n"),
                unclosed: !closed,
            });
            continue;
        }

        // Blank line terminates current paragraph.
        if trimmed.is_empty() {
            flush_para(&mut para_buf, &mut blocks);
            i += 1;
            continue;
        }

        // Horizontal rule.
        if is_horizontal_rule(trimmed) {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(MdBlock::HorizontalRule);
            i += 1;
            continue;
        }

        // ATX Heading (`#` .. `####`).
        if let Some((level, heading_text)) = parse_heading(trimmed) {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(MdBlock::Heading {
                level,
                text: heading_text.to_string(),
            });
            i += 1;
            continue;
        }

        // Markdown table (`| a | b |` followed by `|---|---|`).
        if trimmed.contains('|')
            && i + 1 < lines.len()
            && is_table_separator(lines[i + 1].trim())
        {
            flush_para(&mut para_buf, &mut blocks);
            let headers = split_table_row(trimmed);
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() && lines[i].trim().contains('|') && !lines[i].trim().is_empty() {
                rows.push(split_table_row(lines[i].trim()));
                i += 1;
            }
            blocks.push(MdBlock::Table { headers, rows });
            continue;
        }

        // Blockquote (`> ...`).
        if let Some(quote) = trimmed.strip_prefix('>') {
            flush_para(&mut para_buf, &mut blocks);
            let mut q_lines = vec![quote.trim_start()];
            i += 1;
            while i < lines.len() {
                if let Some(next_q) = lines[i].trim().strip_prefix('>') {
                    q_lines.push(next_q.trim_start());
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MdBlock::Blockquote(q_lines.join("\n")));
            continue;
        }

        // Bullet list item (`- `, `* `, `• `).
        if let Some((depth, item_text)) = parse_bullet_item(line) {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(MdBlock::BulletItem {
                depth,
                text: item_text.to_string(),
            });
            i += 1;
            continue;
        }

        // Numbered list item (`1. `).
        if let Some((depth, marker, item_text)) = parse_numbered_item(line) {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(MdBlock::NumberedItem {
                depth,
                marker,
                text: item_text.to_string(),
            });
            i += 1;
            continue;
        }

        para_buf.push(trimmed);
        i += 1;
    }

    flush_para(&mut para_buf, &mut blocks);
    blocks
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    let chars: Vec<char> = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    chars.len() >= 3
        && (chars.iter().all(|&c| c == '-')
            || chars.iter().all(|&c| c == '*')
            || chars.iter().all(|&c| c == '_'))
}

fn parse_heading(trimmed: &str) -> Option<(u8, &str)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) {
        let rest = &trimmed[hashes..];
        if rest.starts_with(' ') || rest.starts_with('\t') {
            return Some((hashes.min(4) as u8, rest.trim()));
        }
    }
    None
}

fn parse_bullet_item(line: &str) -> Option<(usize, &str)> {
    let leading_spaces = line.bytes().take_while(|&b| b == b' ').count();
    let trimmed = line.trim_start();
    for prefix in ["- ", "* ", "+ ", "• "] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return Some((leading_spaces / 2, rest.trim()));
        }
    }
    None
}

fn parse_numbered_item(line: &str) -> Option<(usize, String, &str)> {
    let leading_spaces = line.bytes().take_while(|&b| b == b' ').count();
    let trimmed = line.trim_start();
    let digit_end = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digit_end > 0 && digit_end <= 4 {
        let after = &trimmed[digit_end..];
        if let Some(rest) = after.strip_prefix(". ").or_else(|| after.strip_prefix(") ")) {
            return Some((
                leading_spaces / 2,
                format!("{}.", &trimmed[..digit_end]),
                rest.trim(),
            ));
        }
    }
    None
}

fn is_table_separator(trimmed: &str) -> bool {
    trimmed.contains('|')
        && trimmed.contains('-')
        && trimmed
            .chars()
            .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
}

fn split_table_row(trimmed: &str) -> Vec<String> {
    let inner = trimmed.trim_matches('|');
    inner.split('|').map(|cell| cell.trim().to_string()).collect()
}

/// Parses inline markdown into plain text + strictly non-overlapping, sorted UTF-8 byte ranges.
fn parse_inline_markdown(input: &str) -> (String, Vec<InlineSpan>) {
    let mut out = String::with_capacity(input.len());
    let mut spans = Vec::new();
    let mut i = 0;

    while i < input.len() {
        let rest = &input[i..];

        // Inline code: `` `...` ``
        if rest.starts_with('`') {
            if let Some(rel_end) = rest[1..].find('`') {
                let code = &rest[1..1 + rel_end];
                if !code.is_empty() {
                    let start = out.len();
                    out.push_str(code);
                    let end = out.len();
                    spans.push(InlineSpan {
                        range: start..end,
                        kind: InlineKind::Code,
                    });
                    i += rel_end + 2;
                    continue;
                }
            }
        }

        // Bold: `**...**` or `__...__`
        let bold_match = ["**", "__"].into_iter().find_map(|delim| {
            if rest.starts_with(delim)
                && let Some(rel_end) = rest[2..].find(delim)
                && rel_end > 0
            {
                Some((&rest[2..2 + rel_end], rel_end + 4))
            } else {
                None
            }
        });
        if let Some((inner, consumed)) = bold_match {
            let start = out.len();
            out.push_str(inner);
            let end = out.len();
            spans.push(InlineSpan {
                range: start..end,
                kind: InlineKind::Bold,
            });
            i += consumed;
            continue;
        }

        // Strikethrough: `~~...~~`
        if rest.starts_with("~~")
            && let Some(rel_end) = rest[2..].find("~~")
            && rel_end > 0
        {
            let inner = &rest[2..2 + rel_end];
            let start = out.len();
            out.push_str(inner);
            let end = out.len();
            spans.push(InlineSpan {
                range: start..end,
                kind: InlineKind::Strike,
            });
            i += rel_end + 4;
            continue;
        }

        // Italic: `*...*` (single asterisk, not followed by space)
        if rest.starts_with('*')
            && !rest.starts_with("**")
            && !rest[1..].starts_with(char::is_whitespace)
            && let Some(rel_end) = rest[1..].find('*')
            && rel_end > 0
        {
            let inner = &rest[1..1 + rel_end];
            let start = out.len();
            out.push_str(inner);
            let end = out.len();
            spans.push(InlineSpan {
                range: start..end,
                kind: InlineKind::Italic,
            });
            i += rel_end + 2;
            continue;
        }

        // Markdown link: `[label](https://...)`
        if rest.starts_with('[')
            && let Some(close_bracket) = rest[1..].find("](")
        {
            let label = &rest[1..1 + close_bracket];
            let after_open = &rest[1 + close_bracket + 2..];
            if let Some(close_paren) = after_open.find(')')
                && !label.is_empty()
            {
                let start = out.len();
                out.push_str(label);
                let end = out.len();
                spans.push(InlineSpan {
                    range: start..end,
                    kind: InlineKind::Link,
                });
                i += 1 + close_bracket + 2 + close_paren + 1;
                continue;
            }
        }

        if let Some(ch) = rest.chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    (out, spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headings_lists_code_and_tables() {
        let md = "### Résumé\n\nTout **fonctionne** avec `nginx -t`.\n\n- Étape **une**\n1. Lancer\n\n```bash\nsudo systemctl reload nginx\n```\n\n| Col A | Col B |\n|---|---|\n| 1 | `ok` |\n";
        let blocks = parse_markdown_blocks(md);
        assert!(matches!(&blocks[0], MdBlock::Heading { level: 3, text } if text == "Résumé"));
        assert!(matches!(&blocks[1], MdBlock::Paragraph(_)));
        assert!(matches!(&blocks[2], MdBlock::BulletItem { depth: 0, .. }));
        assert!(matches!(&blocks[3], MdBlock::NumberedItem { marker, .. } if marker == "1."));
        assert!(matches!(
            &blocks[4],
            MdBlock::CodeBlock { lang, unclosed: false, .. } if lang == "bash"
        ));
        assert!(matches!(
            &blocks[5],
            MdBlock::Table { headers, rows } if headers.len() == 2 && rows.len() == 1
        ));
    }

    #[test]
    fn handles_unclosed_code_fence_while_streaming() {
        let md = "Analyse :\n```sh\ndf -h";
        let blocks = parse_markdown_blocks(md);
        assert_eq!(blocks.len(), 2);
        assert!(matches!(
            &blocks[1],
            MdBlock::CodeBlock { lang, code, unclosed: true }
                if lang == "sh" && code == "df -h"
        ));
    }

    #[test]
    fn inline_spans_are_sorted_non_overlapping_and_utf8_safe() {
        let input = "Vérifie **état** de `nginx.service`, *rapidement* ~~ancien~~ [docs](https://example.com) — fin.";
        let (plain, spans) = parse_inline_markdown(input);
        assert_eq!(
            plain,
            "Vérifie état de nginx.service, rapidement ancien docs — fin."
        );
        let mut prev_end = 0;
        for span in &spans {
            assert!(span.range.start >= prev_end);
            assert!(span.range.start < span.range.end);
            assert!(plain.is_char_boundary(span.range.start));
            assert!(plain.is_char_boundary(span.range.end));
            prev_end = span.range.end;
        }
        assert_eq!(spans.len(), 5);
    }
}
