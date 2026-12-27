//! Cell metrics, incremental row-shaping cache, background coalescing, and prepaint state.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use bssh_gui_core::terminal::TerminalGridSnapshot;
use bssh_gui_core::theme::RgbaColor;
use gpui::{
    Bounds, Font, FontStyle, FontWeight, HitboxBehavior, Hsla, Pixels, Point, Rgba, ShapedLine,
    SharedString, TextRun, UnderlineStyle, Window, point, px, size,
};
use uuid::Uuid;

use super::{TERMINAL_PAD_X, TERMINAL_PAD_Y, TerminalElement, TerminalPrepaintState};
use crate::theme_bridge::FONT_MONO;

pub(super) type BgQuadList = Vec<(Bounds<Pixels>, Rgba)>;
pub(super) type ShapedLineList = Vec<(Point<Pixels>, Arc<ShapedLine>)>;

struct CachedTerminalRows {
    snapshot: Arc<TerminalGridSnapshot>,
    font_size_bits: u32,
    line_height_bits: u32,
    base_bg_bits: [u32; 4],
    bg_runs: Vec<(usize, usize, usize, Rgba)>,
    row_lines: Vec<Option<Arc<ShapedLine>>>,
}

const MAX_CACHED_TERMINALS: usize = 16;

thread_local! {
    static CELL_WIDTH_CACHE: RefCell<HashMap<u32, Pixels>> = RefCell::new(HashMap::new());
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
}

pub(super) fn prepaint_terminal(
    el: &TerminalElement,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) -> TerminalPrepaintState {
    let t_prepaint = std::time::Instant::now();
    let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);

    let clamped_font_size = el.font_size.clamp(9.0, 32.0);
    let font_size = px(clamped_font_size);
    let font_size_bits = clamped_font_size.to_bits();
    let line_height_f32 = (clamped_font_size * el.line_height_ratio.clamp(1.0, 2.2))
        .round()
        .max(12.0);
    let line_height = px(line_height_f32);
    let line_height_bits = line_height_f32.to_bits();

    let base_font = Font {
        family: FONT_MONO.into(),
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
        ..Default::default()
    };

    // Measure exact monospace advance width once per font size and cache it on the UI thread.
    let cell_width = CELL_WIDTH_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        if let Some(&cached) = map.get(&font_size_bits) {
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
        if map.len() >= 32 {
            map.clear();
        }
        map.insert(font_size_bits, width);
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
            selection_quads: Vec::new(),
            cursor_rect: None,
            shaped_lines: Vec::new(),
            snapshot: None,
        };
    };

    let normalized_sel = el.selection.map(|(a, b)| normalize_selection(a, b));
    let base_bg_bits = rgba_bits(el.tokens.bg_base);
    let mut selection_quads: Vec<Bounds<Pixels>> = Vec::new();
    if let Some(((start_col, start_row), (end_col, end_row))) = normalized_sel {
        for (row_idx, row_cells) in snapshot.lines.iter().enumerate() {
            let row_cols = row_cells.len();
            if row_idx >= start_row && row_idx <= end_row && row_cols > 0 {
                let max_col = row_cols - 1;
                let row_sel_start = if row_idx == start_row {
                    start_col.min(max_col)
                } else {
                    0
                };
                let row_sel_end = if row_idx == end_row {
                    end_col.min(max_col)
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

    // Fast-path & incremental per-row shaping cache keyed by ABA-proof Arc<TerminalGridSnapshot>.
    let mut shaped_count = 0usize;
    let mut cache_hit = false;
    let (bg_quads, shaped_lines): (BgQuadList, ShapedLineList) = TERMINAL_ROW_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();

        // 1. Exact snapshot pointer + style match: zero cell scanning, zero text shaping.
        if let Some(cached) = map.get(&el.session_id)
            && Arc::ptr_eq(&cached.snapshot, &snapshot)
            && cached.font_size_bits == font_size_bits
            && cached.line_height_bits == line_height_bits
            && cached.base_bg_bits == base_bg_bits
        {
            cache_hit = true;
            let bg_quads = cached
                .bg_runs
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
                .collect();
            let shaped_lines = cached
                .row_lines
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
                .collect();
            return (bg_quads, shaped_lines);
        }

        // 2. Snapshot changed: reuse unchanged rows from the previous snapshot when font matches.
        let prev = map.remove(&el.session_id);
        let can_reuse_rows = prev.as_ref().is_some_and(|p| {
            p.font_size_bits == font_size_bits && p.line_height_bits == line_height_bits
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

            // Reuse shaped line directly if every cell in this row matches the previous frame.
            if can_reuse_rows
                && let Some(ref prev_entry) = prev
                && prev_entry.snapshot.lines.get(row_idx) == Some(row_cells)
                && let Some(prev_line) = prev_entry.row_lines.get(row_idx)
            {
                row_lines.push(prev_line.clone());
                continue;
            }

            // Trim trailing blank spaces to avoid unnecessary text shaping on empty space.
            let last_visible = row_cells
                .iter()
                .rposition(|cell| sanitize_cell_char(cell.ch) != ' ' || cell.underline)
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
                let ch = sanitize_cell_char(cell.ch);
                let byte_len = ch.len_utf8();
                line_text.push(ch);

                let key = RunStyleKey {
                    fg: cell.fg,
                    bold: cell.bold,
                    italic: cell.italic,
                    underline: cell.underline,
                };

                if active_key == Some(key)
                    && let Some(last_run) = runs.last_mut()
                {
                    last_run.len += byte_len;
                } else {
                    let fg_hsla: Hsla = rgba_from_core(cell.fg).into();
                    let mut font = base_font.clone();
                    if cell.bold {
                        font.weight = FontWeight::BOLD;
                    }
                    if cell.italic {
                        font.style = FontStyle::Italic;
                    }
                    let underline = cell.underline.then(|| UnderlineStyle {
                        thickness: px(1.0),
                        color: Some(fg_hsla),
                        wavy: false,
                    });
                    runs.push(TextRun {
                        len: byte_len,
                        font,
                        color: fg_hsla,
                        background_color: None,
                        underline,
                        strikethrough: None,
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

        let bg_quads = bg_runs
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
            .collect();
        let shaped_lines = row_lines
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
            .collect();

        if map.len() >= MAX_CACHED_TERMINALS {
            map.clear();
        }
        map.insert(
            el.session_id,
            CachedTerminalRows {
                snapshot: Arc::clone(&snapshot),
                font_size_bits,
                line_height_bits,
                base_bg_bits,
                bg_runs,
                row_lines,
            },
        );

        (bg_quads, shaped_lines)
    });

    let cursor_rect = if snapshot.cursor_row < snapshot.rows && snapshot.cursor_col < snapshot.cols
    {
        Some(Bounds {
            origin: point(
                content_origin.x + cell_width * snapshot.cursor_col as f32,
                content_origin.y + line_height * snapshot.cursor_row as f32,
            ),
            size: size(cell_width, line_height),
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
        selection_quads,
        cursor_rect,
        shaped_lines,
        snapshot: Some(snapshot),
    }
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
fn normalize_selection(a: (usize, usize), b: (usize, usize)) -> ((usize, usize), (usize, usize)) {
    if (a.1, a.0) <= (b.1, b.0) {
        (a, b)
    } else {
        (b, a)
    }
}
