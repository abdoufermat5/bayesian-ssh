use std::sync::Arc;
use std::sync::atomic::Ordering;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use uuid::Uuid;

use super::color::{map_cursor_shape, mode_flags_from_term_mode, resolve_color};
use crate::osc::ShellRunState;
use crate::terminal::hyperlinks::detect_row_urls;
use crate::terminal::{
    GridPoint, SessionManager, TerminalCellSnapshot, TerminalGridSnapshot, palette_cache_key,
};
use crate::theme::ThemePalette;

impl SessionManager {
    pub fn extract_text(&self, id: Uuid, start: (usize, usize), end: (usize, usize)) -> String {
        let Some(entry) = self.get_entry(id) else {
            return String::new();
        };
        let session = entry
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let grid = session.term.grid();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        if cols == 0 || rows == 0 {
            return String::new();
        }

        let ((start_col, start_row), (end_col, end_row)) =
            if start.1 > end.1 || (start.1 == end.1 && start.0 > end.0) {
                (end, start)
            } else {
                (start, end)
            };

        let max_col = cols.saturating_sub(1);
        let max_row = rows.saturating_sub(1);
        let start_row = start_row.min(max_row);
        let end_row = end_row.min(max_row);
        let display_offset = grid.display_offset() as i32;

        extract_grid_range(
            grid,
            GridPoint {
                line: start_row as i32 - display_offset,
                col: start_col.min(max_col),
            },
            GridPoint {
                line: end_row as i32 - display_offset,
                col: end_col.min(max_col),
            },
        )
    }

    pub fn extract_text_grid(&self, id: Uuid, start: GridPoint, end: GridPoint) -> String {
        let Some(entry) = self.get_entry(id) else {
            return String::new();
        };
        let session = entry
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        extract_grid_range(session.term.grid(), start, end)
    }

    /// Reads up to `max_lines` ending at the bottom viewport line (`rows - 1`),
    /// pulling into scrollback history when needed. Never panics on empty or missing sessions.
    pub fn tail_lines(&self, id: Uuid, max_lines: usize) -> String {
        if max_lines == 0 {
            return String::new();
        }
        let Some(entry) = self.get_entry(id) else {
            return String::new();
        };
        let session = entry
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let grid = session.term.grid();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        if cols == 0 || rows == 0 {
            return String::new();
        }
        let topmost = -(grid.history_size() as i32);
        let bottommost = rows as i32 - 1;
        let span = (max_lines.min(i32::MAX as usize) as i32).saturating_sub(1);
        let start_line = bottommost.saturating_sub(span).max(topmost);
        extract_grid_range(
            grid,
            GridPoint {
                line: start_line,
                col: 0,
            },
            GridPoint {
                line: bottommost,
                col: cols - 1,
            },
        )
    }

    pub fn last_cwd(&self, id: Uuid) -> Option<String> {
        let entry = self.get_entry(id)?;
        let session = entry
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        session.osc.cwd().map(ToOwned::to_owned)
    }

    pub fn shell_state(&self, id: Uuid) -> ShellRunState {
        let Some(entry) = self.get_entry(id) else {
            return ShellRunState::default();
        };
        entry
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .osc
            .shell_state()
    }

    pub fn block_count(&self, id: Uuid) -> usize {
        let Some(entry) = self.get_entry(id) else {
            return 0;
        };
        entry
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .osc
            .blocks()
            .len()
    }

    pub fn select_all_range(&self, id: Uuid) -> Option<(GridPoint, GridPoint)> {
        let entry = self.get_entry(id)?;
        let session = entry
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let grid = session.term.grid();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        if cols == 0 || rows == 0 {
            return None;
        }
        let top = -(grid.history_size() as i32);
        let bottom = rows as i32 - 1;
        Some((
            GridPoint { line: top, col: 0 },
            GridPoint {
                line: bottom,
                col: cols - 1,
            },
        ))
    }

    /// Returns a generation-cached shared grid snapshot (`O(1)` `Arc::clone` when unchanged).
    pub fn snapshot_grid_shared(
        &self,
        id: Uuid,
        palette: &ThemePalette,
    ) -> Option<Arc<TerminalGridSnapshot>> {
        let palette_key = palette_cache_key(palette);
        let entry = self.get_entry(id)?;
        let mut session = entry
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Clear pending output flag BEFORE snapshotting while holding the per-session lock
        // so any concurrent feed_output is guaranteed to emit a fresh notification.
        entry.output_pending.store(false, Ordering::Release);

        if let Some((cached_gen, cached_key, ref snap)) = session.cached_snapshot
            && cached_gen == session.generation
            && cached_key == palette_key
        {
            return Some(Arc::clone(snap));
        }

        let grid = session.term.grid();
        let colors = session.term.colors();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        let display_offset = grid.display_offset();
        let history_size = grid.history_size();
        let display_offset_i32 = display_offset as i32;
        let modes = mode_flags_from_term_mode(*session.term.mode());
        let cursor_shape = map_cursor_shape(session.term.cursor_style().shape);

        let mut lines = Vec::with_capacity(rows);
        let mut row_text = String::with_capacity(cols);
        let mut col_map = Vec::with_capacity(cols);

        for row in 0..rows {
            let line_idx = Line(row as i32 - display_offset_i32);
            let mut row_cells = Vec::with_capacity(cols);
            let mut last_osc8: Option<Arc<str>> = None;
            row_text.clear();
            col_map.clear();

            for col in 0..cols {
                let cell = &grid[line_idx][Column(col)];
                let mut fg = resolve_color(cell.fg, colors, palette, true);
                let mut bg = resolve_color(cell.bg, colors, palette, false);
                if cell.flags.contains(Flags::INVERSE) {
                    std::mem::swap(&mut fg, &mut bg);
                }
                let wide_spacer = cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
                if !wide_spacer {
                    row_text.push(cell.c);
                    col_map.push(col);
                }

                let hyperlink = cell.hyperlink().map(|link| {
                    let uri = link.uri();
                    if let Some(ref prev) = last_osc8
                        && prev.as_ref() == uri
                    {
                        Arc::clone(prev)
                    } else {
                        let shared: Arc<str> = Arc::from(uri);
                        last_osc8 = Some(Arc::clone(&shared));
                        shared
                    }
                });
                if hyperlink.is_none() {
                    last_osc8 = None;
                }

                row_cells.push(TerminalCellSnapshot {
                    ch: cell.c,
                    fg,
                    bg,
                    bold: cell.flags.contains(Flags::BOLD),
                    italic: cell.flags.contains(Flags::ITALIC),
                    underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
                    dim: cell.flags.contains(Flags::DIM),
                    strikeout: cell.flags.contains(Flags::STRIKEOUT),
                    wide_spacer,
                    hyperlink,
                });
            }

            for (char_start, char_end, url) in detect_row_urls(&row_text) {
                if let Some((start_col, end_col)) =
                    map_char_span_to_cols(&col_map, char_start, char_end)
                {
                    for cell in &mut row_cells[start_col..end_col.min(cols)] {
                        if cell.hyperlink.is_none() {
                            cell.hyperlink = Some(Arc::clone(&url));
                        }
                    }
                }
            }

            lines.push(row_cells);
        }

        let cursor = grid.cursor.point;
        let max_col = cols.saturating_sub(1);
        let max_row = rows.saturating_sub(1) as i32;
        let cursor_col = cursor.column.0.min(max_col);
        let cursor_row = (cursor.line.0 + display_offset_i32).clamp(0, max_row) as usize;

        let snap = Arc::new(TerminalGridSnapshot {
            cols,
            rows,
            cursor_col,
            cursor_row,
            display_offset,
            history_size,
            show_cursor: modes.show_cursor,
            cursor_shape,
            modes,
            lines,
        });
        session.cached_snapshot = Some((session.generation, palette_key, Arc::clone(&snap)));
        Some(snap)
    }

    pub fn snapshot_grid(&self, id: Uuid, palette: &ThemePalette) -> Option<TerminalGridSnapshot> {
        self.snapshot_grid_shared(id, palette)
            .map(|arc| (*arc).clone())
    }

    pub fn hyperlink_at(&self, id: Uuid, col: usize, row: usize) -> Option<String> {
        let entry = self.get_entry(id)?;
        let session = entry
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let grid = session.term.grid();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        if col >= cols || row >= rows {
            return None;
        }
        let line_idx = Line(row as i32 - grid.display_offset() as i32);
        if let Some(link) = grid[line_idx][Column(col)].hyperlink() {
            return Some(link.uri().to_string());
        }

        let mut row_text = String::with_capacity(cols);
        let mut col_map = Vec::with_capacity(cols);
        for c in 0..cols {
            let cell = &grid[line_idx][Column(c)];
            if !cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                row_text.push(cell.c);
                col_map.push(c);
            }
        }
        for (char_start, char_end, url) in detect_row_urls(&row_text) {
            if let Some((start_col, end_col)) =
                map_char_span_to_cols(&col_map, char_start, char_end)
                && col >= start_col
                && col < end_col
            {
                return Some(url.to_string());
            }
        }
        None
    }
}

fn extract_grid_range(
    grid: &alacritty_terminal::grid::Grid<alacritty_terminal::term::cell::Cell>,
    start: GridPoint,
    end: GridPoint,
) -> String {
    let cols = grid.columns();
    let rows = grid.screen_lines();
    if cols == 0 || rows == 0 {
        return String::new();
    }

    let (start, end) = if start > end {
        (end, start)
    } else {
        (start, end)
    };
    let topmost = -(grid.history_size() as i32);
    let bottommost = rows as i32 - 1;
    if start.line > bottommost || end.line < topmost {
        return String::new();
    }

    let max_col = cols.saturating_sub(1);
    let start_line = start.line.max(topmost);
    let end_line = end.line.min(bottommost);
    let start_col = if start.line < topmost {
        0
    } else {
        start.col.min(max_col)
    };
    let end_col = if end.line > bottommost {
        max_col
    } else {
        end.col.min(max_col)
    };

    let mut lines = Vec::with_capacity((end_line - start_line + 1) as usize);
    for line_i32 in start_line..=end_line {
        let line_idx = Line(line_i32);
        let col_from = if line_i32 == start_line { start_col } else { 0 };
        let col_to = if line_i32 == end_line {
            end_col
        } else {
            max_col
        };
        let mut text = String::new();
        if col_from <= col_to {
            for col in col_from..=col_to {
                let cell = &grid[line_idx][Column(col)];
                if !cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    text.push(cell.c);
                }
            }
        }
        lines.push(text.trim_end_matches(' ').to_string());
    }

    lines.join("\n")
}

pub(super) fn map_char_span_to_cols(
    col_map: &[usize],
    char_start: usize,
    char_end: usize,
) -> Option<(usize, usize)> {
    if char_start >= char_end || char_end > col_map.len() {
        return None;
    }
    Some((col_map[char_start], col_map[char_end - 1] + 1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{EventBus, PqcBadge};

    #[test]
    fn tail_lines_and_osc_getters_handle_missing_and_live_sessions() {
        let mgr = SessionManager::new(EventBus::new());
        let missing = Uuid::new_v4();
        assert_eq!(mgr.tail_lines(missing, 10), "");
        assert_eq!(mgr.last_cwd(missing), None);
        assert_eq!(mgr.shell_state(missing), ShellRunState::Idle);
        assert_eq!(mgr.block_count(missing), 0);

        let id = mgr.open_virtual_session(
            "ctx-test".into(),
            "local://shell".into(),
            PqcBadge::Unknown,
            false,
            40,
            4,
            "l1\r\nl2\r\nl3\r\nl4\r\nl5",
        );
        assert_eq!(mgr.tail_lines(id, 0), "");
        assert_eq!(mgr.tail_lines(id, 2), "l4\nl5");
        assert_eq!(mgr.tail_lines(id, 5), "l1\nl2\nl3\nl4\nl5");
        assert_eq!(mgr.tail_lines(id, 50), "l1\nl2\nl3\nl4\nl5");
        assert_eq!(mgr.tail_lines(id, usize::MAX), "l1\nl2\nl3\nl4\nl5");

        mgr.feed_output(
            id,
            b"\x1b]7;file://host/srv/app\x07\x1b]133;A\x07\x1b]133;B\x07ls\x1b]133;C\x07",
        );
        assert_eq!(mgr.last_cwd(id).as_deref(), Some("/srv/app"));
        assert_eq!(mgr.shell_state(id), ShellRunState::Running);
        assert_eq!(mgr.block_count(id), 0);

        mgr.feed_output(id, b"ok\n\x1b]133;D;0\x07");
        assert_eq!(mgr.shell_state(id), ShellRunState::Idle);
        assert_eq!(mgr.block_count(id), 1);
    }
}
