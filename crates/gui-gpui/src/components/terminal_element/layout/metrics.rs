//! Monospace cell-width measurement cache, scrollbar geometry, cursor resolution,
//! and selection normalization helpers for `TerminalElement`.

use std::cell::RefCell;
use std::collections::VecDeque;

use bssh_gui_core::settings_store::CursorStyleSetting;
use bssh_gui_core::terminal::{GridPoint, TerminalCursorShape};
use gpui::{Bounds, Font, Hsla, Pixels, SharedString, TextRun, Window, px};

use crate::components::terminal_element::RenderedCursorShape;

const MAX_CELL_WIDTH_ENTRIES: usize = 32;
const SCROLLBAR_PAD_Y: f32 = 4.0;
const SCROLLBAR_MIN_THUMB: f32 = 18.0;

thread_local! {
    static CELL_WIDTH_CACHE: RefCell<VecDeque<((String, u32), Pixels)>> =
        const { RefCell::new(VecDeque::new()) };
}

/// Measures exact monospace advance width once per `(font_family, font_size)` on the UI thread.
pub(super) fn measure_cell_width(
    font_family: &str,
    clamped_font_size: f32,
    base_font: &Font,
    probe_color: Hsla,
    window: &mut Window,
) -> Pixels {
    let font_size = px(clamped_font_size);
    let font_size_bits = clamped_font_size.to_bits();
    CELL_WIDTH_CACHE.with(|cache| {
        let mut entries = cache.borrow_mut();
        if let Some((_, cached)) = entries
            .iter()
            .find(|((fam, sz), _)| fam == font_family && *sz == font_size_bits)
        {
            return *cached;
        }
        let probe_run = TextRun {
            len: 1,
            font: base_font.clone(),
            color: probe_color,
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
        if entries.len() >= MAX_CELL_WIDTH_ENTRIES {
            entries.pop_front();
        }
        entries.push_back(((font_family.to_owned(), font_size_bits), width));
        width
    })
}

pub(super) fn scrollbar_metrics(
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
pub(in crate::components::terminal_element) fn scrollbar_offset_from_y(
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

pub(super) fn resolve_cursor_shape(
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

#[inline]
pub(super) fn normalize_selection(a: GridPoint, b: GridPoint) -> (GridPoint, GridPoint) {
    if a <= b { (a, b) } else { (b, a) }
}
