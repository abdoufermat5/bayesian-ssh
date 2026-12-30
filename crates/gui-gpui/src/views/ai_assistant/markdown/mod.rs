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

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};
use uuid::Uuid;

use self::parser::{MdBlock, parse_markdown_blocks};
use self::render_blocks::{build_styled_text, render_code_block, render_table};
use crate::app::BsshWorkspace;
use crate::theme_bridge::{FONT_MONO, PaletteTokens};

const MAX_MD_CACHE_ENTRIES: usize = 256;

type MarkdownCacheKey = (Uuid, bool, usize, u64);
type MarkdownCacheValue = (u64, Arc<Vec<MdBlock>>);

#[derive(Default)]
struct MarkdownCache {
    tick: u64,
    entries: HashMap<MarkdownCacheKey, MarkdownCacheValue>,
}

thread_local! {
    static MARKDOWN_BLOCK_CACHE: RefCell<MarkdownCache> = RefCell::new(MarkdownCache::default());
}

#[inline]
fn hash_markdown(content: &str) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0100_0000_01b3;
    let mut h = FNV_OFFSET ^ (content.len() as u64);
    for &b in content.as_bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(FNV_PRIME);
    }
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^ (h >> 31)
}

fn cached_parse_markdown_blocks(
    entry_id: Uuid,
    is_reasoning: bool,
    content: &str,
) -> Arc<Vec<MdBlock>> {
    let key = (
        entry_id,
        is_reasoning,
        content.len(),
        hash_markdown(content),
    );
    MARKDOWN_BLOCK_CACHE.with(|cache| {
        let mut cache_ref = cache.borrow_mut();
        cache_ref.tick = cache_ref.tick.wrapping_add(1);
        let tick = cache_ref.tick;
        if let Some((last_used, blocks)) = cache_ref.entries.get_mut(&key) {
            *last_used = tick;
            return Arc::clone(blocks);
        }
        let parsed = Arc::new(parse_markdown_blocks(content));
        if cache_ref.entries.len() >= MAX_MD_CACHE_ENTRIES
            && let Some(oldest) = cache_ref
                .entries
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .map(|(k, _)| *k)
        {
            cache_ref.entries.remove(&oldest);
        }
        cache_ref.entries.insert(key, (tick, Arc::clone(&parsed)));
        parsed
    })
}

/// Renders Markdown content cleanly inside the AI Assistant panel.
pub(super) fn render_markdown(
    entry_id: Uuid,
    content: &str,
    entry_idx: usize,
    base_size: f32,
    muted: bool,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let blocks = cached_parse_markdown_blocks(entry_id, muted, content);
    let mut col = div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .gap(px(6.0));
    let mut code_counter: usize = 0;

    for (b_idx, block) in blocks.iter().enumerate() {
        match block {
            MdBlock::Heading { level, text } => {
                let (size, weight, top_pad) = match *level {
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
                        .child(build_styled_text(text, tokens)),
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
                        .child(build_styled_text(text, tokens)),
                );
            }
            MdBlock::BulletItem { depth, text } => {
                let depth = *depth;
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
                                .child(build_styled_text(text, tokens)),
                        ),
                );
            }
            MdBlock::NumberedItem {
                depth,
                marker,
                text,
            } => {
                let indent = ((*depth).min(4) as f32) * 12.0;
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
                                .child(marker.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(base_size))
                                .line_height(px(base_size * 1.46))
                                .text_color(color)
                                .child(build_styled_text(text, tokens)),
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
                        .child(build_styled_text(text, tokens)),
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
                    code_id, lang, code, *unclosed, tokens, cx,
                ));
            }
            MdBlock::Table { headers, rows } => {
                col = col.child(render_table(
                    entry_idx.saturating_mul(1000) + b_idx,
                    headers,
                    rows,
                    base_size,
                    tokens,
                ));
            }
        }
    }

    col.into_any_element()
}
