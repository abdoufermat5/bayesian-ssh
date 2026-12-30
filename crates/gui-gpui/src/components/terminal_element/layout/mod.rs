//! Cell metrics, incremental row-shaping cache, background coalescing, and prepaint state.

mod cells;
mod metrics;

use std::sync::Arc;

use gpui::{
    Bounds, Font, FontStyle, FontWeight, HitboxBehavior, Pixels, Point, Rgba, ShapedLine, Window,
    point, px, size,
};

pub use self::cells::evict_terminal_row_cache;
pub(super) use self::cells::sanitize_cell_char;
use self::cells::shape_and_cache_rows;
pub(super) use self::metrics::scrollbar_offset_from_y;
use self::metrics::{
    measure_cell_width, normalize_selection, resolve_cursor_shape, scrollbar_metrics,
};
use super::{
    CursorDraw, SCROLLBAR_RIGHT_INSET, SCROLLBAR_THUMB_WIDTH, TERMINAL_PAD_X, TERMINAL_PAD_Y,
    TerminalElement, TerminalPrepaintState,
};
use crate::theme_bridge::FONT_MONO;

pub(super) type BgQuadList = Vec<(Bounds<Pixels>, Rgba)>;
pub(super) type ShapedLineList = Vec<(Point<Pixels>, Arc<ShapedLine>)>;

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
    let line_height_f32 = (clamped_font_size * el.options.line_height_ratio.clamp(1.0, 2.2))
        .round()
        .max(12.0);
    let line_height = px(line_height_f32);

    let base_font = Font {
        family: font_family.to_owned().into(),
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
        ..Default::default()
    };

    let cell_width = measure_cell_width(
        font_family,
        clamped_font_size,
        &base_font,
        el.tokens.text_primary.into(),
        window,
    );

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

    let (bg_quads, shaped_lines, shaped_count, cache_hit) = shape_and_cache_rows(
        el,
        &snapshot,
        font_family,
        clamped_font_size.to_bits(),
        line_height_f32.to_bits(),
        font_size,
        &base_font,
        content_origin,
        cell_width,
        line_height,
        window,
    );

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
