//! Streaming-safe Markdown renderer for the GPUI AI Assistant panel.
//!
//! Parses headings, fenced code blocks (with language header, Copy, and shell Insert buttons),
//! ordered/unordered lists, blockquotes, horizontal rules, tables, and inline spans (`**bold**`,
//! `*italic*`, `` `code` ``, `~~strike~~`, `[label](url)`) using GPUI's native `StyledText`
//! wrapping layout.

mod parser;
mod render_blocks;
#[cfg(test)]
mod tests;

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use self::parser::{MdBlock, parse_markdown_blocks};
use self::render_blocks::{build_styled_text, render_code_block, render_table};
use crate::app::BsshWorkspace;
use crate::theme_bridge::{FONT_MONO, PaletteTokens};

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
