//! Cell metrics, incremental row-shaping cache, background coalescing, and prepaint state.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use bssh_gui_core::settings_store::CursorStyleSetting;
use bssh_gui_core::terminal::{
    GridPoint, TerminalCellSnapshot, TerminalCursorShape, TerminalGridSnapshot,
};
use bssh_gui_core::theme::RgbaColor;
use gpui::{
    Bounds, Font, FontStyle, FontWeight, HitboxBehavior, Hsla, Pixels, Point, Rgba, ShapedLine,
    SharedString, StrikethroughStyle, TextRun, UnderlineStyle, Window, point, px, size,
};
use uuid::Uuid;

use super::{
    CursorDraw, RenderedCursorShape, SCROLLBAR_RIGHT_INSET, SCROLLBAR_THUMB_WIDTH, TERMINAL_PAD_X,
    TERMINAL_PAD_Y, TerminalElement, TerminalPrepaintState,
};
use crate::theme_bridge::FONT_MONO;

pub(super) type BgQuadList = Vec<(Bounds<Pixels>, Rgba)>;
pub(super) type ShapedLineList = Vec<(Point<Pixels>, Arc<ShapedLine>)>;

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
const MAX_CELL_WIDTH_ENTRIES: usize = 32;
const SCROLLBAR_PAD_Y: f32 = 4.0;
const SCROLLBAR_MIN_THUMB: f32 = 18.0;
const DIM_ALPHA_MULTIPLIER: f32 = 0.62;

thread_local! {
    static CELL_WIDTH_CACHE: RefCell<HashMap<(String, u32), Pixels>> =
        RefCell::new(HashMap::new());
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

pub(super) fn prepaint_terminal(
    el: &TerminalElement,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) -> TerminalPrepaintState {
    let t_prepaint = std::time::Instant::now();
    let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);

    let trimmed_family = el.options.font_family.trim();
    let font_family: &str = if trimmed_family.is_empty() {
        FONT_MONO
    } else {
        trimmed_family
    };

    let clamped_font_size = el.options.font_size.clamp(9.0, 32.0);
    let font_size = px(clamped_font_size);
    let font_size_bits = clamped_font_size.to_bits();
    let line_height_f32 = (clamped_font_size * el.options.line_height_ratio.clamp(1.0, 2.2))
        .round()
        .max(12.0);
    let line_height = px(line_height_f32);
    let line_height_bits = line_height_f32.to_bits();

    let base_font = Font {
        family: font_family.to_owned().into(),
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
        ..Default::default()
    };

    // Measure exact monospace advance width once per (font_family, font_size) on the UI thread.
    let cell_width = CELL_WIDTH_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        if let Some((_, &cached)) = map
            .iter()
            .find(|((fam, sz), _)| fam == font_family && *sz == font_size_bits)
        {
            return cached;
        }
        let probe_run = TextRun {
            len: 1,
            font: base_font.clone(),
            color: el.tokens.text_primary.into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let probe_line = window.text_system().shape_line(
            SharedString::new_static("M"),
            font_size,
            &[probe_run],
            None,
        );
        let measured_width = probe_line.width();
        let width = if measured_width.as_f32() > 1.0 {
            measured_width
        } else {
            px((clamped_font_size * 0.6).max(6.0))
        };
        if map.len() >= MAX_CELL_WIDTH_ENTRIES {
            map.clear();
        }
        map.insert((font_family.to_owned(), font_size_bits), width);
        width
    });

    let pad_x = px(TERMINAL_PAD_X);
    let pad_y = px(TERMINAL_PAD_Y);
    let content_origin = point(bounds.left() + pad_x, bounds.top() + pad_y);
    let usable_width = (bounds.size.width - pad_x * 2.0).max(cell_width);
    let usable_height = (bounds.size.height - pad_y * 2.0).max(line_height);

    let cols_u16 = ((usable_width / cell_width).floor() as u16).clamp(20, 400);
    let rows_u16 = ((usable_height / line_height).floor() as u16).clamp(5, 200);

    // Automatically resize the PTY & terminal emulator grid whenever layout bounds change.
    if bounds.size.width.as_f32() > 20.0
        && bounds.size.height.as_f32() > 20.0
        && el.sessions.grid_dimensions(el.session_id)
            != Some((cols_u16 as usize, rows_u16 as usize))
    {
        let _ = el.sessions.resize(el.session_id, cols_u16, rows_u16);
    }

    let Some(snapshot) = el.sessions.snapshot_grid_shared(el.session_id, &el.palette) else {
        return TerminalPrepaintState {
            hitbox,
            content_origin,
            cell_width,
            line_height,
            cols: cols_u16 as usize,
            rows: rows_u16 as usize,
            bg_quads: Vec::new(),
            search_quads: Vec::new(),
            selection_quads: Vec::new(),
            cursor_draw: None,
            scrollbar_thumb: None,
            hyperlink_hovered: false,
            shaped_lines: Vec::new(),
            snapshot: None,
        };
    };

    let display_offset_i32 = snapshot.display_offset as i32;
    let base_bg_bits = rgba_bits(el.tokens.bg_base);
    let accent_steel_bits = rgba_bits(el.tokens.accent_steel);
    let accent_steel_hsla: Hsla = el.tokens.accent_steel.into();
    let hovered_link = el.options.hovered_link.as_deref();

    // Grid-anchored selection quads stay locked to scrollback lines as the viewport scrolls.
    let normalized_sel = el.options.selection.map(|(a, b)| normalize_selection(a, b));
    let mut selection_quads: Vec<Bounds<Pixels>> = Vec::new();
    if let Some((start, end)) = normalized_sel {
        let start_vp_row = start.line.saturating_add(display_offset_i32);
        let end_vp_row = end.line.saturating_add(display_offset_i32);
        for (row_idx, row_cells) in snapshot.lines.iter().enumerate() {
            let row_i32 = row_idx as i32;
            let row_cols = row_cells.len();
            if row_i32 >= start_vp_row && row_i32 <= end_vp_row && row_cols > 0 {
                let max_col = row_cols - 1;
                let row_sel_start = if row_i32 == start_vp_row {
                    start.col.min(max_col)
                } else {
                    0
                };
                let row_sel_end = if row_i32 == end_vp_row {
                    end.col.min(max_col)
                } else {
                    max_col
                };
                if row_sel_start <= row_sel_end {
                    let row_y = content_origin.y + line_height * row_idx as f32;
                    selection_quads.push(Bounds {
                        origin: point(content_origin.x + cell_width * row_sel_start as f32, row_y),
                        size: size(
                            cell_width * (row_sel_end - row_sel_start + 1) as f32,
                            line_height,
                        ),
                    });
                }
            }
        }
    }

    // Search match highlight quads for matches visible in the current viewport.
    let mut search_quads: Vec<(Bounds<Pixels>, bool)> = Vec::new();
    for (idx, m) in el.options.search_matches.iter().enumerate() {
        let vp_row = m.line.saturating_add(display_offset_i32);
        if vp_row >= 0
            && let Some(row_cells) = snapshot.lines.get(vp_row as usize)
        {
            let row_cols = row_cells.len();
            let start_col = m.start_col.min(row_cols);
            let end_col = m.end_col.min(row_cols);
            if end_col > start_col {
                let is_active = el.options.active_search_match == Some(idx);
                let row_y = content_origin.y + line_height * vp_row as f32;
                search_quads.push((
                    Bounds {
                        origin: point(content_origin.x + cell_width * start_col as f32, row_y),
                        size: size(cell_width * (end_col - start_col) as f32, line_height),
                    },
                    is_active,
                ));
            }
        }
    }

    // Fast-path & incremental per-row shaping cache keyed by ABA-proof Arc<TerminalGridSnapshot>.
    let mut shaped_count = 0usize;
    let mut cache_hit = false;
    let (bg_quads, shaped_lines): (BgQuadList, ShapedLineList) = TERMINAL_ROW_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();

        // 1. Exact snapshot pointer + font + theme + hover state match: zero work.
        if let Some(cached) = map.get(&el.session_id)
            && Arc::ptr_eq(&cached.snapshot, &snapshot)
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
                snapshot: Arc::clone(&snapshot),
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

    // Cursor geometry: respect DECTCEM (show_cursor), scrollback offset, DECSCUSR, and user preference.
    let cursor_draw = if snapshot.show_cursor
        && snapshot.display_offset == 0
        && snapshot.cursor_row < snapshot.rows
        && snapshot.cursor_col < snapshot.cols
    {
        resolve_cursor_shape(snapshot.cursor_shape, el.options.cursor_style).map(|shape| {
            CursorDraw {
                rect: Bounds {
                    origin: point(
                        content_origin.x + cell_width * snapshot.cursor_col as f32,
                        content_origin.y + line_height * snapshot.cursor_row as f32,
                    ),
                    size: size(cell_width, line_height),
                },
                shape,
            }
        })
    } else {
        None
    };

    // Thin scrollbar thumb when scrollback history exists.
    let scrollbar_thumb = if snapshot.history_size > 0 {
        let (track_top, _, thumb_height, scrollable_px) =
            scrollbar_metrics(bounds, snapshot.rows, snapshot.history_size);
        let frac_from_top =
            1.0 - (snapshot.display_offset as f32 / snapshot.history_size as f32).clamp(0.0, 1.0);
        let thumb_y = track_top + scrollable_px * frac_from_top;
        Some(Bounds {
            origin: point(bounds.right() - px(SCROLLBAR_RIGHT_INSET), thumb_y),
            size: size(px(SCROLLBAR_THUMB_WIDTH), thumb_height),
        })
    } else {
        None
    };

    tracing::debug!(
        target: "bssh_perf",
        prepaint_ms = format_args!("{:.2}", t_prepaint.elapsed().as_secs_f64() * 1000.0),
        rows = snapshot.rows,
        cols = snapshot.cols,
        shaped_lines = shaped_lines.len(),
        newly_shaped = shaped_count,
        cache_hit,
        bg_quads = bg_quads.len(),
        "TerminalElement::prepaint"
    );

    TerminalPrepaintState {
        hitbox,
        content_origin,
        cell_width,
        line_height,
        cols: snapshot.cols.max(1),
        rows: snapshot.rows.max(1),
        bg_quads,
        search_quads,
        selection_quads,
        cursor_draw,
        scrollbar_thumb,
        hyperlink_hovered: hovered_link.is_some(),
        shaped_lines,
        snapshot: Some(snapshot),
    }
}

fn scrollbar_metrics(
    bounds: Bounds<Pixels>,
    rows: usize,
    history_size: usize,
) -> (Pixels, Pixels, Pixels, Pixels) {
    let track_top = bounds.top() + px(SCROLLBAR_PAD_Y);
    let track_height = (bounds.size.height - px(SCROLLBAR_PAD_Y * 2.0)).max(px(12.0));
    let total_lines = (rows + history_size).max(1) as f32;
    let visible_lines = rows.max(1) as f32;
    let thumb_height = (track_height * (visible_lines / total_lines))
        .max(px(SCROLLBAR_MIN_THUMB))
        .min(track_height);
    let scrollable_px = (track_height - thumb_height).max(px(0.0));
    (track_top, track_height, thumb_height, scrollable_px)
}

/// Converts a pointer Y coordinate along the scrollbar track into a `display_offset`
/// (`0` at bottom, `history_size` at top).
pub(super) fn scrollbar_offset_from_y(
    pos_y: Pixels,
    bounds: Bounds<Pixels>,
    rows: usize,
    history_size: usize,
) -> usize {
    if history_size == 0 {
        return 0;
    }
    let (track_top, _track_height, thumb_height, scrollable_px) =
        scrollbar_metrics(bounds, rows, history_size);
    let denom = scrollable_px.as_f32();
    if denom <= f32::EPSILON {
        return 0;
    }
    let rel_y = (pos_y - track_top - thumb_height * 0.5).as_f32();
    let frac_from_top = (rel_y / denom).clamp(0.0, 1.0);
    ((1.0 - frac_from_top) * history_size as f32)
        .round()
        .clamp(0.0, history_size as f32) as usize
}

fn resolve_cursor_shape(
    term_shape: TerminalCursorShape,
    pref: CursorStyleSetting,
) -> Option<RenderedCursorShape> {
    match term_shape {
        TerminalCursorShape::Hidden => None,
        TerminalCursorShape::Beam => Some(RenderedCursorShape::Beam),
        TerminalCursorShape::Underline => Some(RenderedCursorShape::Underline),
        TerminalCursorShape::HollowBlock => Some(RenderedCursorShape::HollowBlock),
        TerminalCursorShape::Block => Some(match pref {
            CursorStyleSetting::Block => RenderedCursorShape::Block,
            CursorStyleSetting::Beam => RenderedCursorShape::Beam,
            CursorStyleSetting::Underline => RenderedCursorShape::Underline,
        }),
    }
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
pub(super) fn sanitize_cell_char(ch: char) -> char {
    if ch == '\0' || ch == '\n' || ch == '\r' {
        ' '
    } else {
        ch
    }
}

#[inline]
fn normalize_selection(a: GridPoint, b: GridPoint) -> (GridPoint, GridPoint) {
    if a <= b { (a, b) } else { (b, a) }
}
