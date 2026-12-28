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

struct CachedTerminalRows {
    snapshot: Arc<TerminalGridSnapshot>,
    font_family: String,
    font_size_bits: u32,
    line_height_bits: u32,
    base_bg_bits: [u32; 4],
    accent_steel_bits: [u32; 4],
    hovered_link: Option<String>,
    bg_runs: Vec<(usize, usize, usize, Rgba)>,
    row_lines: Vec<Option<Arc<ShapedLine>>>,
}

const MAX_CACHED_TERMINALS: usize = 16;
const DIM_ALPHA_MULTIPLIER: f32 = 0.62;

thread_local! {
    static TERMINAL_ROW_CACHE: RefCell<HashMap<Uuid, CachedTerminalRows>> =
        RefCell::new(HashMap::new());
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

    let mut shaped_count = 0usize;
    let mut cache_hit = false;
    let (bg_quads, shaped_lines) = TERMINAL_ROW_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();

        // 1. Exact snapshot pointer + font + theme + hover state match: zero work.
        if let Some(cached) = map.get(&el.session_id)
            && Arc::ptr_eq(&cached.snapshot, snapshot)
            && cached.font_family == font_family
            && cached.font_size_bits == font_size_bits
            && cached.line_height_bits == line_height_bits
            && cached.base_bg_bits == base_bg_bits
            && cached.accent_steel_bits == accent_steel_bits
            && cached.hovered_link.as_deref() == hovered_link
        {
            cache_hit = true;
            let bg_quads =
                materialize_bg_quads(&cached.bg_runs, content_origin, cell_width, line_height);
            let shaped_lines =
                materialize_shaped_lines(&cached.row_lines, content_origin, line_height);
            return (bg_quads, shaped_lines);
        }

        // 2. Snapshot or style changed: reuse unchanged rows when font metrics match.
        let prev = map.remove(&el.session_id);
        let can_reuse_rows = prev.as_ref().is_some_and(|p| {
            p.font_family == font_family
                && p.font_size_bits == font_size_bits
                && p.line_height_bits == line_height_bits
        });
        let hover_state_same = prev.as_ref().is_some_and(|p| {
            p.hovered_link.as_deref() == hovered_link
                && (hovered_link.is_none() || p.accent_steel_bits == accent_steel_bits)
        });

        let mut bg_runs: Vec<(usize, usize, usize, Rgba)> = Vec::new();
        let mut row_lines: Vec<Option<Arc<ShapedLine>>> = Vec::with_capacity(snapshot.lines.len());

        for (row_idx, row_cells) in snapshot.lines.iter().enumerate() {
            let row_cols = row_cells.len();

            // Coalesce contiguous non-default background runs into single GPU quads.
            let mut bg_run: Option<(usize, Rgba)> = None;
            for (col_idx, cell) in row_cells.iter().enumerate() {
                let candidate = rgba_from_core(cell.bg);
                let non_default = candidate.a > 0.01 && !is_base_bg(candidate, el.tokens.bg_base);
                match (bg_run, non_default) {
                    (Some((_, prev_bg)), true) if prev_bg == candidate => {}
                    (Some((start_col, prev_bg)), true) => {
                        bg_runs.push((row_idx, start_col, col_idx - start_col, prev_bg));
                        bg_run = Some((col_idx, candidate));
                    }
                    (Some((start_col, prev_bg)), false) => {
                        bg_runs.push((row_idx, start_col, col_idx - start_col, prev_bg));
                        bg_run = None;
                    }
                    (None, true) => {
                        bg_run = Some((col_idx, candidate));
                    }
                    (None, false) => {}
                }
            }
            if let Some((start_col, prev_bg)) = bg_run {
                bg_runs.push((row_idx, start_col, row_cols - start_col, prev_bg));
            }

            // Reuse shaped line directly if every cell & hover state in this row matches previous frame.
            if can_reuse_rows
                && let Some(ref prev_entry) = prev
                && prev_entry.snapshot.lines.get(row_idx) == Some(row_cells)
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

        let bg_quads = materialize_bg_quads(&bg_runs, content_origin, cell_width, line_height);
        let shaped_lines = materialize_shaped_lines(&row_lines, content_origin, line_height);

        if map.len() >= MAX_CACHED_TERMINALS {
            map.clear();
        }
        map.insert(
            el.session_id,
            CachedTerminalRows {
                snapshot: Arc::clone(snapshot),
                font_family: font_family.to_owned(),
                font_size_bits,
                line_height_bits,
                base_bg_bits,
                accent_steel_bits,
                hovered_link: el.options.hovered_link.clone(),
                bg_runs,
                row_lines,
            },
        );

        (bg_quads, shaped_lines)
    });

    (bg_quads, shaped_lines, shaped_count, cache_hit)
}

fn materialize_bg_quads(
    bg_runs: &[(usize, usize, usize, Rgba)],
    content_origin: Point<Pixels>,
    cell_width: Pixels,
    line_height: Pixels,
) -> BgQuadList {
    bg_runs
        .iter()
        .map(|&(row_idx, start_col, span, color)| {
            (
                Bounds {
                    origin: point(
                        content_origin.x + cell_width * start_col as f32,
                        content_origin.y + line_height * row_idx as f32,
                    ),
                    size: size(cell_width * span as f32, line_height),
                },
                color,
            )
        })
        .collect()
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
