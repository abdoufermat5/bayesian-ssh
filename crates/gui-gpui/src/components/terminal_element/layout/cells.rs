//! Incremental per-row shaping cache, background run coalescing, and cell color/glyph helpers.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use bssh_gui_core::terminal::{TerminalCellSnapshot, TerminalGridSnapshot};
use bssh_gui_core::theme::RgbaColor;
use gpui::{
    Bounds, Font, FontStyle, FontWeight, Hsla, Pixels, Point, Rgba, ShapedLine, SharedString,
    StrikethroughStyle, TextRun, UnderlineStyle, Window, point, px, size,
};
use uuid::Uuid;

use super::{BgQuadList, ShapedLineList};
use crate::components::terminal_element::TerminalElement;

type RowCacheKey = (Uuid, u32, u32);
type RowBgRun = (usize, usize, Rgba);

struct CachedTerminalRows {
    snapshot: Arc<TerminalGridSnapshot>,
    font_family: String,
    base_bg_bits: [u32; 4],
    accent_steel_bits: [u32; 4],
    hovered_link: Option<String>,
    row_hashes: Vec<u64>,
    row_bg_runs: Vec<Vec<RowBgRun>>,
    row_lines: Vec<Option<Arc<ShapedLine>>>,
    last_used_tick: u64,
}

#[derive(Default)]
struct TerminalRowCache {
    tick: u64,
    entries: HashMap<RowCacheKey, CachedTerminalRows>,
}

const MAX_CACHED_TERMINALS: usize = 16;
const DIM_ALPHA_MULTIPLIER: f32 = 0.62;

thread_local! {
    static TERMINAL_ROW_CACHE: RefCell<TerminalRowCache> =
        RefCell::new(TerminalRowCache::default());
}

/// Evicts all cached shaped-row entries for a closed terminal session.
pub fn evict_terminal_row_cache(session_id: Uuid) {
    TERMINAL_ROW_CACHE.with(|cache| {
        cache
            .borrow_mut()
            .entries
            .retain(|(sid, _, _), _| *sid != session_id);
    });
}

#[inline]
fn hash_row(row_cells: &[TerminalCellSnapshot]) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0100_0000_01b3;
    let mut h = FNV_OFFSET ^ (row_cells.len() as u64);
    for cell in row_cells {
        let flags = (u32::from(cell.bold))
            | (u32::from(cell.italic) << 1)
            | (u32::from(cell.underline) << 2)
            | (u32::from(cell.dim) << 3)
            | (u32::from(cell.strikeout) << 4)
            | (u32::from(cell.wide_spacer) << 5);
        let word1 = ((cell.ch as u64) << 32) | u64::from(flags);
        h = (h ^ word1).wrapping_mul(FNV_PRIME);
        let fg_bits = u32::from_le_bytes([cell.fg.r, cell.fg.g, cell.fg.b, cell.fg.a]);
        let bg_bits = u32::from_le_bytes([cell.bg.r, cell.bg.g, cell.bg.b, cell.bg.a]);
        let color_word = (u64::from(fg_bits) << 32) | u64::from(bg_bits);
        h = (h ^ color_word).wrapping_mul(FNV_PRIME);
        if let Some(ref link) = cell.hyperlink {
            for &b in link.as_bytes() {
                h = (h ^ u64::from(b)).wrapping_mul(FNV_PRIME);
            }
            h = (h ^ 0xff).wrapping_mul(FNV_PRIME);
        }
    }
    // SplitMix64 finalizer for strong bit dispersion.
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^ (h >> 31)
}

#[inline]
fn rgba_bits(c: Rgba) -> [u32; 4] {
    [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()]
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct RunStyleKey {
    fg: RgbaColor,
    bold: bool,
    italic: bool,
    underline: bool,
    dim: bool,
    strikeout: bool,
    link_hovered: bool,
}

/// Fast-path & incremental per-row shaping cache keyed by ABA-proof `Arc<TerminalGridSnapshot>`.
#[expect(
    clippy::too_many_arguments,
    reason = "precomputed metrics and colors avoid re-deriving them per row"
)]
pub(super) fn shape_and_cache_rows(
    el: &TerminalElement,
    snapshot: &Arc<TerminalGridSnapshot>,
    font_family: &str,
    font_size_bits: u32,
    line_height_bits: u32,
    font_size: Pixels,
    base_font: &Font,
    content_origin: Point<Pixels>,
    cell_width: Pixels,
    line_height: Pixels,
    window: &mut Window,
) -> (BgQuadList, ShapedLineList, usize, bool) {
    let base_bg_bits = rgba_bits(el.tokens.bg_base);
    let accent_steel_bits = rgba_bits(el.tokens.accent_steel);
    let accent_steel_hsla: Hsla = el.tokens.accent_steel.into();
    let hovered_link = el.options.hovered_link.as_deref();

    let cache_key: RowCacheKey = (el.session_id, font_size_bits, line_height_bits);
    let mut shaped_count = 0usize;
    let mut cache_hit = false;
    let (bg_quads, shaped_lines) = TERMINAL_ROW_CACHE.with(|cache| {
        let mut cache_ref = cache.borrow_mut();
        cache_ref.tick = cache_ref.tick.wrapping_add(1);
        let current_tick = cache_ref.tick;

        // 1. Exact snapshot pointer + font + theme + hover state match: zero work.
        if let Some(cached) = cache_ref.entries.get_mut(&cache_key)
            && Arc::ptr_eq(&cached.snapshot, snapshot)
            && cached.font_family == font_family
            && cached.base_bg_bits == base_bg_bits
            && cached.accent_steel_bits == accent_steel_bits
            && cached.hovered_link.as_deref() == hovered_link
        {
            cached.last_used_tick = current_tick;
            cache_hit = true;
            let bg_quads =
                materialize_bg_quads(&cached.row_bg_runs, content_origin, cell_width, line_height);
            let shaped_lines =
                materialize_shaped_lines(&cached.row_lines, content_origin, line_height);
            return (bg_quads, shaped_lines);
        }

        // 2. Snapshot or style changed: reuse unchanged rows via fast per-row hash.
        let prev = cache_ref.entries.remove(&cache_key);
        let can_reuse_rows = prev.as_ref().is_some_and(|p| p.font_family == font_family);
        let bg_base_same = prev
            .as_ref()
            .is_some_and(|p| p.base_bg_bits == base_bg_bits);
        let hover_state_same = prev.as_ref().is_some_and(|p| {
            p.hovered_link.as_deref() == hovered_link
                && (hovered_link.is_none() || p.accent_steel_bits == accent_steel_bits)
        });

        let row_count = snapshot.lines.len();
        let mut row_hashes: Vec<u64> = Vec::with_capacity(row_count);
        let mut row_bg_runs: Vec<Vec<RowBgRun>> = Vec::with_capacity(row_count);
        let mut row_lines: Vec<Option<Arc<ShapedLine>>> = Vec::with_capacity(row_count);

        for (row_idx, row_cells) in snapshot.lines.iter().enumerate() {
            let row_hash = hash_row(row_cells);
            row_hashes.push(row_hash);

            let prev_hash_matches = prev
                .as_ref()
                .and_then(|p| p.row_hashes.get(row_idx).copied())
                == Some(row_hash);

            // Reuse coalesced background runs when row hash and base background match.
            if prev_hash_matches
                && bg_base_same
                && let Some(prev_bg) = prev.as_ref().and_then(|p| p.row_bg_runs.get(row_idx))
            {
                row_bg_runs.push(prev_bg.clone());
            } else {
                let row_cols = row_cells.len();
                let mut runs_for_row: Vec<RowBgRun> = Vec::new();
                let mut bg_run: Option<(usize, Rgba)> = None;
                for (col_idx, cell) in row_cells.iter().enumerate() {
                    let candidate = rgba_from_core(cell.bg);
                    let non_default =
                        candidate.a > 0.01 && !is_base_bg(candidate, el.tokens.bg_base);
                    match (bg_run, non_default) {
                        (Some((_, prev_bg)), true) if prev_bg == candidate => {}
                        (Some((start_col, prev_bg)), true) => {
                            runs_for_row.push((start_col, col_idx - start_col, prev_bg));
                            bg_run = Some((col_idx, candidate));
                        }
                        (Some((start_col, prev_bg)), false) => {
                            runs_for_row.push((start_col, col_idx - start_col, prev_bg));
                            bg_run = None;
                        }
                        (None, true) => {
                            bg_run = Some((col_idx, candidate));
                        }
                        (None, false) => {}
                    }
                }
                if let Some((start_col, prev_bg)) = bg_run {
                    runs_for_row.push((start_col, row_cols - start_col, prev_bg));
                }
                row_bg_runs.push(runs_for_row);
            }

            // Reuse shaped line directly when per-row hash & hover state match previous frame.
            if can_reuse_rows
                && prev_hash_matches
                && let Some(ref prev_entry) = prev
                && (hover_state_same
                    || (!row_contains_link(row_cells, prev_entry.hovered_link.as_deref())
                        && !row_contains_link(row_cells, hovered_link)))
                && let Some(prev_line) = prev_entry.row_lines.get(row_idx)
            {
                row_lines.push(prev_line.clone());
                continue;
            }

            // Trim trailing blank spaces to avoid unnecessary text shaping on empty space.
            let last_visible = row_cells
                .iter()
                .rposition(|cell| {
                    let is_hovered =
                        hovered_link.is_some_and(|h| cell.hyperlink.as_deref() == Some(h));
                    (!cell.wide_spacer && sanitize_cell_char(cell.ch) != ' ')
                        || cell.underline
                        || cell.strikeout
                        || is_hovered
                })
                .map(|idx| idx + 1)
                .unwrap_or(0);

            if last_visible == 0 {
                row_lines.push(None);
                continue;
            }

            let mut line_text = String::with_capacity(last_visible);
            let mut runs: Vec<TextRun> = Vec::new();
            let mut active_key: Option<RunStyleKey> = None;

            for cell in row_cells.iter().take(last_visible) {
                // Wide char spacer cells emit an ASCII space so GPUI's `force_width`
                // advances the column metric by exactly one cell without shifting later glyphs.
                let ch = if cell.wide_spacer {
                    ' '
                } else {
                    sanitize_cell_char(cell.ch)
                };
                let byte_len = ch.len_utf8();
                line_text.push(ch);

                let link_hovered =
                    hovered_link.is_some_and(|h| cell.hyperlink.as_deref() == Some(h));
                let key = RunStyleKey {
                    fg: cell.fg,
                    bold: cell.bold,
                    italic: cell.italic,
                    underline: cell.underline,
                    dim: cell.dim,
                    strikeout: cell.strikeout,
                    link_hovered,
                };

                if active_key == Some(key)
                    && let Some(last_run) = runs.last_mut()
                {
                    last_run.len += byte_len;
                } else {
                    let mut fg_rgba = rgba_from_core(cell.fg);
                    if cell.dim {
                        fg_rgba.a *= DIM_ALPHA_MULTIPLIER;
                    }
                    let fg_hsla: Hsla = fg_rgba.into();

                    let mut font = base_font.clone();
                    if cell.bold {
                        font.weight = FontWeight::BOLD;
                    }
                    if cell.italic {
                        font.style = FontStyle::Italic;
                    }

                    let underline = if link_hovered {
                        Some(UnderlineStyle {
                            thickness: px(1.0),
                            color: Some(accent_steel_hsla),
                            wavy: false,
                        })
                    } else if cell.underline {
                        Some(UnderlineStyle {
                            thickness: px(1.0),
                            color: Some(fg_hsla),
                            wavy: false,
                        })
                    } else {
                        None
                    };

                    let strikethrough = cell.strikeout.then(|| StrikethroughStyle {
                        thickness: px(1.0),
                        color: Some(fg_hsla),
                    });

                    runs.push(TextRun {
                        len: byte_len,
                        font,
                        color: fg_hsla,
                        background_color: None,
                        underline,
                        strikethrough,
                    });
                    active_key = Some(key);
                }
            }

            if !line_text.is_empty() {
                let shaped = Arc::new(window.text_system().shape_line(
                    SharedString::from(line_text),
                    font_size,
                    &runs,
                    Some(cell_width),
                ));
                shaped_count += 1;
                row_lines.push(Some(shaped));
            } else {
                row_lines.push(None);
            }
        }

        let bg_quads = materialize_bg_quads(&row_bg_runs, content_origin, cell_width, line_height);
        let shaped_lines = materialize_shaped_lines(&row_lines, content_origin, line_height);

        if cache_ref.entries.len() >= MAX_CACHED_TERMINALS
            && let Some(oldest_key) = cache_ref
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used_tick)
                .map(|(k, _)| *k)
        {
            cache_ref.entries.remove(&oldest_key);
        }
        cache_ref.entries.insert(
            cache_key,
            CachedTerminalRows {
                snapshot: Arc::clone(snapshot),
                font_family: font_family.to_owned(),
                base_bg_bits,
                accent_steel_bits,
                hovered_link: el.options.hovered_link.clone(),
                row_hashes,
                row_bg_runs,
                row_lines,
                last_used_tick: current_tick,
            },
        );

        (bg_quads, shaped_lines)
    });

    (bg_quads, shaped_lines, shaped_count, cache_hit)
}

fn materialize_bg_quads(
    row_bg_runs: &[Vec<RowBgRun>],
    content_origin: Point<Pixels>,
    cell_width: Pixels,
    line_height: Pixels,
) -> BgQuadList {
    let mut quads = Vec::new();
    for (row_idx, runs) in row_bg_runs.iter().enumerate() {
        let y = content_origin.y + line_height * row_idx as f32;
        for &(start_col, span, color) in runs {
            quads.push((
                Bounds {
                    origin: point(content_origin.x + cell_width * start_col as f32, y),
                    size: size(cell_width * span as f32, line_height),
                },
                color,
            ));
        }
    }
    quads
}

fn materialize_shaped_lines(
    row_lines: &[Option<Arc<ShapedLine>>],
    content_origin: Point<Pixels>,
    line_height: Pixels,
) -> ShapedLineList {
    row_lines
        .iter()
        .enumerate()
        .filter_map(|(row_idx, line)| {
            line.as_ref().map(|arc| {
                (
                    point(
                        content_origin.x,
                        content_origin.y + line_height * row_idx as f32,
                    ),
                    Arc::clone(arc),
                )
            })
        })
        .collect()
}

fn row_contains_link(row_cells: &[TerminalCellSnapshot], link: Option<&str>) -> bool {
    let Some(target) = link else {
        return false;
    };
    row_cells
        .iter()
        .any(|cell| cell.hyperlink.as_deref() == Some(target))
}

#[inline]
fn rgba_from_core(c: RgbaColor) -> Rgba {
    let (r, g, b, a) = c.as_f32_rgba();
    Rgba { r, g, b, a }
}

#[inline]
fn is_base_bg(bg: Rgba, base: Rgba) -> bool {
    (bg.r - base.r).abs() < 0.02 && (bg.g - base.g).abs() < 0.02 && (bg.b - base.b).abs() < 0.02
}

#[inline]
pub(in crate::components::terminal_element) fn sanitize_cell_char(ch: char) -> char {
    if ch == '\0' || ch == '\n' || ch == '\r' {
        ' '
    } else {
        ch
    }
}
