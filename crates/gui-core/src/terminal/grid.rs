use std::sync::Arc;

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};
use anyhow::{Result, anyhow};
use base64::Engine as _;
use portable_pty::PtySize;
use regex::RegexBuilder;
use uuid::Uuid;

use super::hyperlinks::detect_row_urls;
use super::listener::TermSideEffect;
use super::{
    GridPoint, SessionManager, TermSize, TerminalCellSnapshot, TerminalCursorShape,
    TerminalGridSnapshot, TerminalModeFlags, TerminalSearchMatch, TerminalSessionSummary,
    palette_cache_key,
};
use crate::events::CoreEvent;
use crate::osc::{CommandBlock, OscEvent};
use crate::theme::{RgbaColor, ThemePalette};

const BRACKETED_PASTE_START: &str = "\x1b[200~";
const BRACKETED_PASTE_END: &str = "\x1b[201~";
const SEARCH_REGEX_SIZE_LIMIT: usize = 1 << 20;

impl SessionManager {
    pub fn feed_output(&self, id: Uuid, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let (bus, recorder, finished_blocks, side_effects_arc) = {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let bus = guard.bus.clone();
            let recorder = guard.recorder.clone();
            let mut finished = Vec::new();
            let side_effects_arc = if let Some(session) = guard.sessions.get_mut(&id) {
                for ev in session.osc.feed_bytes(bytes) {
                    if let OscEvent::CommandFinished(block) = ev {
                        finished.push(block);
                    }
                }
                session.parser.advance(&mut session.term, bytes);
                session.generation = session.generation.wrapping_add(1);
                session.cached_snapshot = None;
                Arc::clone(&session.side_effects)
            } else {
                return;
            };
            (bus, recorder, finished, side_effects_arc)
        };

        let side_effects = {
            let mut queue = side_effects_arc
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            std::mem::take(&mut *queue)
        };

        recorder.record_output(id, bytes);

        for effect in side_effects {
            match effect {
                TermSideEffect::PtyWrite(data) => {
                    let _ = self.write_input(id, data.as_bytes());
                }
                TermSideEffect::ClipboardWrite(text) => {
                    bus.emit(CoreEvent::TerminalClipboardWrite {
                        session_id: id,
                        text,
                    });
                }
                TermSideEffect::ClipboardReadRequest => {
                    bus.emit(CoreEvent::TerminalClipboardReadRequest { session_id: id });
                }
                TermSideEffect::Title(title) => {
                    if !title.is_empty() {
                        let mut guard = self
                            .inner
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        if let Some(session) = guard.sessions.get_mut(&id) {
                            session.title = title.clone();
                        }
                    }
                    bus.emit(CoreEvent::TerminalTitleChanged {
                        session_id: id,
                        title,
                    });
                }
                TermSideEffect::Bell => {
                    bus.emit(CoreEvent::TerminalBell { session_id: id });
                }
            }
        }

        // Emit dirty-signal without cloning raw PTY byte buffers on every read chunk.
        bus.emit(CoreEvent::SessionOutput {
            session_id: id,
            bytes: Vec::new(),
        });
        for block in finished_blocks {
            bus.emit(CoreEvent::CommandFinished {
                session_id: id,
                block,
            });
        }
    }

    pub fn resize(&self, id: Uuid, cols: u16, rows: u16) -> Result<()> {
        let safe_cols = cols.max(10);
        let safe_rows = rows.max(2);
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let session = guard
            .sessions
            .get_mut(&id)
            .ok_or_else(|| anyhow!("session {id} not found"))?;
        session.term.resize(TermSize {
            columns: safe_cols as usize,
            screen_lines: safe_rows as usize,
        });
        session.generation = session.generation.wrapping_add(1);
        session.cached_snapshot = None;
        if let Some(pty) = session.pty.as_ref() {
            pty.master.resize(PtySize {
                rows: safe_rows,
                cols: safe_cols,
                pixel_width: 0,
                pixel_height: 0,
            })?;
        }
        Ok(())
    }

    pub fn mode_flags(&self, id: Uuid) -> TerminalModeFlags {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .sessions
            .get(&id)
            .map(|s| mode_flags_from_term_mode(*s.term.mode()))
            .unwrap_or_default()
    }

    pub fn scroll_display(&self, id: Uuid, delta_lines: i32) {
        self.apply_scroll(id, Scroll::Delta(delta_lines), true);
    }

    pub fn scroll_to_bottom(&self, id: Uuid) {
        self.apply_scroll(id, Scroll::Bottom, false);
    }

    pub fn scroll_to_top(&self, id: Uuid) {
        self.apply_scroll(id, Scroll::Top, false);
    }

    pub fn scroll_to_offset(&self, id: Uuid, offset: usize) {
        let bus = {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(session) = guard.sessions.get_mut(&id) else {
                return;
            };
            let current = session.term.grid().display_offset();
            let target = offset.min(session.term.grid().history_size());
            if target == current {
                return;
            }
            let delta = target as i32 - current as i32;
            session.term.scroll_display(Scroll::Delta(delta));
            session.generation = session.generation.wrapping_add(1);
            session.cached_snapshot = None;
            guard.bus.clone()
        };
        bus.emit(CoreEvent::SessionOutput {
            session_id: id,
            bytes: Vec::new(),
        });
    }

    pub fn scroll_to_line(&self, id: Uuid, line: i32) {
        let target_offset = {
            let guard = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(session) = guard.sessions.get(&id) else {
                return;
            };
            let grid = session.term.grid();
            let cur_offset = grid.display_offset() as i32;
            let rows_i32 = grid.screen_lines() as i32;
            let viewport_row = line.saturating_add(cur_offset);
            if viewport_row >= 0 && viewport_row < rows_i32 {
                return;
            }
            let centered = (rows_i32 / 2).saturating_sub(line);
            centered.clamp(0, grid.history_size() as i32) as usize
        };
        self.scroll_to_offset(id, target_offset);
    }

    pub fn clear_scrollback(&self, id: Uuid) {
        let bus = {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(session) = guard.sessions.get_mut(&id) else {
                return;
            };
            session.term.grid_mut().clear_history();
            session.generation = session.generation.wrapping_add(1);
            session.cached_snapshot = None;
            guard.bus.clone()
        };
        bus.emit(CoreEvent::SessionOutput {
            session_id: id,
            bytes: Vec::new(),
        });
    }

    fn apply_scroll(&self, id: Uuid, scroll: Scroll, always_emit: bool) {
        let bus = {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(session) = guard.sessions.get_mut(&id) else {
                return;
            };
            let prev = session.term.grid().display_offset();
            session.term.scroll_display(scroll);
            let next = session.term.grid().display_offset();
            if !always_emit && prev == next {
                return;
            }
            session.generation = session.generation.wrapping_add(1);
            session.cached_snapshot = None;
            guard.bus.clone()
        };
        bus.emit(CoreEvent::SessionOutput {
            session_id: id,
            bytes: Vec::new(),
        });
    }

    pub fn grid_dimensions(&self, id: Uuid) -> Option<(usize, usize)> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let session = guard.sessions.get(&id)?;
        Some((session.term.columns(), session.term.screen_lines()))
    }

    pub fn viewport_to_grid_point(&self, id: Uuid, col: usize, row: usize) -> Option<GridPoint> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let session = guard.sessions.get(&id)?;
        let grid = session.term.grid();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        if cols == 0 || rows == 0 {
            return None;
        }
        let clamped_col = col.min(cols.saturating_sub(1));
        let clamped_row = row.min(rows.saturating_sub(1));
        let line = clamped_row as i32 - grid.display_offset() as i32;
        Some(GridPoint {
            line,
            col: clamped_col,
        })
    }

    pub fn grid_point_to_viewport(&self, id: Uuid, point: GridPoint) -> Option<(usize, usize)> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let session = guard.sessions.get(&id)?;
        let grid = session.term.grid();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        if cols == 0 || rows == 0 {
            return None;
        }
        let viewport_row = point.line.saturating_add(grid.display_offset() as i32);
        if viewport_row < 0 || viewport_row >= rows as i32 {
            return None;
        }
        Some((point.col.min(cols.saturating_sub(1)), viewport_row as usize))
    }

    pub fn extract_text(&self, id: Uuid, start: (usize, usize), end: (usize, usize)) -> String {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(session) = guard.sessions.get(&id) else {
            return String::new();
        };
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
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(session) = guard.sessions.get(&id) else {
            return String::new();
        };
        extract_grid_range(session.term.grid(), start, end)
    }

    pub fn select_all_range(&self, id: Uuid) -> Option<(GridPoint, GridPoint)> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let session = guard.sessions.get(&id)?;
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
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let session = guard.sessions.get_mut(&id)?;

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
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let session = guard.sessions.get(&id)?;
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

    pub fn format_paste_bytes(&self, id: Uuid, text: &str, trim_trailing_newline: bool) -> Vec<u8> {
        let content = if trim_trailing_newline {
            text.trim_end_matches(['\r', '\n'])
        } else {
            text
        };
        if self.mode_flags(id).bracketed_paste {
            let sanitized = content.replace(BRACKETED_PASTE_END, "");
            let mut out = String::with_capacity(
                BRACKETED_PASTE_START.len() + sanitized.len() + BRACKETED_PASTE_END.len(),
            );
            out.push_str(BRACKETED_PASTE_START);
            out.push_str(&sanitized);
            out.push_str(BRACKETED_PASTE_END);
            out.into_bytes()
        } else {
            content.as_bytes().to_vec()
        }
    }

    pub fn respond_osc52_clipboard(&self, id: Uuid, text: &str) {
        let encoded = base64::engine::general_purpose::STANDARD.encode(text.as_bytes());
        let payload = format!("\x1b]52;c;{encoded}\x07");
        let _ = self.write_input(id, payload.as_bytes());
    }

    pub fn list_sessions(&self) -> Vec<TerminalSessionSummary> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .order
            .iter()
            .filter_map(|id| guard.sessions.get(id))
            .map(|s| TerminalSessionSummary {
                id: s.id,
                title: s.title.clone(),
                host_uri: s.host_uri.clone(),
                workspace: s.workspace.clone(),
                pqc: s.pqc.clone(),
                cwd: s.osc.cwd().map(ToOwned::to_owned),
                progress: *s.osc.progress(),
                is_prod: s.is_prod,
                popped_out: s.popped_out,
                mux_attached: s.mux_attached,
                last_error_block: s.osc.last_error_block().cloned(),
            })
            .collect()
    }

    /// Records which workspace environment spawned `id` so cross-workspace sessions stay identifiable.
    pub fn set_session_workspace(&self, id: Uuid, workspace: impl Into<String>) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(session) = guard.sessions.get_mut(&id) {
            session.workspace = workspace.into();
        }
    }

    /// Closes all sessions whose origin workspace differs from `active_workspace`, returning closed IDs.
    pub fn close_sessions_outside_workspace(&self, active_workspace: &str) -> Vec<Uuid> {
        let foreign_ids: Vec<Uuid> = {
            let guard = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard
                .order
                .iter()
                .copied()
                .filter(|id| {
                    guard
                        .sessions
                        .get(id)
                        .is_some_and(|s| s.workspace != active_workspace)
                })
                .collect()
        };
        for id in &foreign_ids {
            self.close_session(*id);
        }
        foreign_ids
    }

    pub fn set_popped_out(&self, id: Uuid, popped: bool) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(session) = guard.sessions.get_mut(&id) {
            session.popped_out = popped;
        }
    }

    pub fn last_command_block(&self, id: Uuid) -> Option<CommandBlock> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .sessions
            .get(&id)
            .and_then(|s| s.osc.blocks().last().cloned())
    }

    pub fn search_lines(&self, id: Uuid, query: &str) -> Vec<usize> {
        let needle = query.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(session) = guard.sessions.get(&id) else {
            return Vec::new();
        };
        let grid = session.term.grid();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        if cols == 0 || rows == 0 {
            return Vec::new();
        }
        let display_offset = grid.display_offset() as i32;
        let mut matches = Vec::new();
        let mut line_buf = String::with_capacity(cols);
        for row in 0..rows {
            let line_idx = Line(row as i32 - display_offset);
            line_buf.clear();
            for col in 0..cols {
                let cell = &grid[line_idx][Column(col)];
                if !cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    line_buf.push(cell.c);
                }
            }
            if line_buf.to_ascii_lowercase().contains(&needle) {
                matches.push(row);
            }
        }
        matches
    }

    /// Returns `true` when `query` compiles cleanly as a scrollback search regular expression.
    #[must_use]
    pub fn is_valid_search_regex(query: &str, case_sensitive: bool) -> bool {
        RegexBuilder::new(query)
            .case_insensitive(!case_sensitive)
            .size_limit(SEARCH_REGEX_SIZE_LIMIT)
            .build()
            .is_ok()
    }

    pub fn search_scrollback(
        &self,
        id: Uuid,
        query: &str,
        case_sensitive: bool,
        use_regex: bool,
    ) -> Vec<TerminalSearchMatch> {
        if query.is_empty() {
            return Vec::new();
        }
        let pattern = if use_regex {
            query.to_string()
        } else {
            regex::escape(query)
        };
        let Ok(compiled) = RegexBuilder::new(&pattern)
            .case_insensitive(!case_sensitive)
            .size_limit(SEARCH_REGEX_SIZE_LIMIT)
            .build()
        else {
            return Vec::new();
        };

        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(session) = guard.sessions.get(&id) else {
            return Vec::new();
        };
        let grid = session.term.grid();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        if cols == 0 || rows == 0 {
            return Vec::new();
        }

        let top = -(grid.history_size() as i32);
        let bottom = rows as i32 - 1;
        let mut matches = Vec::new();
        let mut line_buf = String::with_capacity(cols);
        let mut col_map = Vec::with_capacity(cols);

        for line_i32 in top..=bottom {
            let line_idx = Line(line_i32);
            line_buf.clear();
            col_map.clear();
            for col in 0..cols {
                let cell = &grid[line_idx][Column(col)];
                if !cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    line_buf.push(cell.c);
                    col_map.push(col);
                }
            }

            let mut byte_pos = 0usize;
            let mut char_pos = 0usize;
            for m in compiled.find_iter(&line_buf) {
                if m.start() == m.end() {
                    continue;
                }
                char_pos += line_buf[byte_pos..m.start()].chars().count();
                let match_chars = line_buf[m.start()..m.end()].chars().count();
                let end_char = char_pos + match_chars;
                if let Some((start_col, end_col)) =
                    map_char_span_to_cols(&col_map, char_pos, end_char)
                {
                    matches.push(TerminalSearchMatch {
                        line: line_i32,
                        start_col,
                        end_col,
                    });
                }
                byte_pos = m.end();
                char_pos = end_char;
            }
        }

        matches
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

fn map_char_span_to_cols(
    col_map: &[usize],
    char_start: usize,
    char_end: usize,
) -> Option<(usize, usize)> {
    if char_start >= char_end || char_end > col_map.len() {
        return None;
    }
    Some((col_map[char_start], col_map[char_end - 1] + 1))
}

fn mode_flags_from_term_mode(mode: TermMode) -> TerminalModeFlags {
    TerminalModeFlags {
        bracketed_paste: mode.contains(TermMode::BRACKETED_PASTE),
        app_cursor: mode.contains(TermMode::APP_CURSOR),
        mouse_mode: mode.intersects(TermMode::MOUSE_MODE),
        sgr_mouse: mode.contains(TermMode::SGR_MOUSE),
        alt_screen: mode.contains(TermMode::ALT_SCREEN),
        show_cursor: mode.contains(TermMode::SHOW_CURSOR),
    }
}

fn map_cursor_shape(shape: CursorShape) -> TerminalCursorShape {
    match shape {
        CursorShape::Block => TerminalCursorShape::Block,
        CursorShape::Beam => TerminalCursorShape::Beam,
        CursorShape::Underline => TerminalCursorShape::Underline,
        CursorShape::HollowBlock => TerminalCursorShape::HollowBlock,
        CursorShape::Hidden => TerminalCursorShape::Hidden,
    }
}

fn resolve_color(color: Color, colors: &Colors, palette: &ThemePalette, is_fg: bool) -> RgbaColor {
    match color {
        Color::Spec(rgb) => RgbaColor {
            r: rgb.r,
            g: rgb.g,
            b: rgb.b,
            a: 255,
        },
        Color::Indexed(idx) => {
            if let Some(rgb) = colors[idx as usize] {
                RgbaColor {
                    r: rgb.r,
                    g: rgb.g,
                    b: rgb.b,
                    a: 255,
                }
            } else {
                xterm_256_color(idx, palette)
            }
        }
        Color::Named(named) => {
            if let Some(rgb) = colors[named] {
                return RgbaColor {
                    r: rgb.r,
                    g: rgb.g,
                    b: rgb.b,
                    a: 255,
                };
            }
            match named {
                NamedColor::Foreground | NamedColor::BrightForeground => palette.text_primary,
                NamedColor::Background => palette.bg_base,
                NamedColor::Cursor => palette.cta_bg,
                NamedColor::Black | NamedColor::DimBlack => palette.bg_elevated,
                NamedColor::BrightBlack => palette.text_muted,
                NamedColor::Red | NamedColor::BrightRed | NamedColor::DimRed => palette.status_err,
                NamedColor::Green | NamedColor::BrightGreen | NamedColor::DimGreen => {
                    palette.status_ok
                }
                NamedColor::Yellow | NamedColor::BrightYellow | NamedColor::DimYellow => {
                    palette.status_warn
                }
                NamedColor::Blue | NamedColor::BrightBlue | NamedColor::DimBlue => {
                    palette.accent_steel
                }
                NamedColor::Magenta | NamedColor::BrightMagenta | NamedColor::DimMagenta => {
                    palette.accent_steel
                }
                NamedColor::Cyan | NamedColor::BrightCyan | NamedColor::DimCyan => {
                    palette.accent_sage
                }
                NamedColor::White | NamedColor::BrightWhite | NamedColor::DimWhite => {
                    if is_fg {
                        palette.text_primary
                    } else {
                        palette.text_secondary
                    }
                }
                _ => {
                    if is_fg {
                        palette.text_secondary
                    } else {
                        palette.bg_base
                    }
                }
            }
        }
    }
}

fn xterm_256_color(idx: u8, palette: &ThemePalette) -> RgbaColor {
    match idx {
        0 => palette.bg_elevated,
        1 => palette.status_err,
        2 => palette.status_ok,
        3 => palette.status_warn,
        4 => palette.accent_steel,
        5 => palette.accent_steel,
        6 => palette.accent_sage,
        7 => palette.text_secondary,
        8 => palette.text_muted,
        9 => palette.status_err,
        10 => palette.status_ok,
        11 => palette.status_warn,
        12 => palette.accent_steel,
        13 => palette.accent_steel,
        14 => palette.accent_sage,
        15 => palette.text_primary,
        16..=231 => {
            let v = idx - 16;
            let r = v / 36;
            let g = (v % 36) / 6;
            let b = v % 6;
            let level = |n: u8| if n == 0 { 0 } else { 55 + n * 40 };
            RgbaColor {
                r: level(r),
                g: level(g),
                b: level(b),
                a: 255,
            }
        }
        232..=255 => {
            let gray = 8 + (idx - 232) * 10;
            RgbaColor {
                r: gray,
                g: gray,
                b: gray,
                a: 255,
            }
        }
    }
}
