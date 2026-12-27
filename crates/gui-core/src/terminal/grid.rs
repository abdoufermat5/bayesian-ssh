use std::sync::Arc;

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor};
use anyhow::{Result, anyhow};
use portable_pty::PtySize;
use uuid::Uuid;

use super::{
    SessionManager, TermSize, TerminalCellSnapshot, TerminalGridSnapshot, TerminalSessionSummary,
    palette_cache_key,
};
use crate::events::CoreEvent;
use crate::osc::{CommandBlock, OscEvent};
use crate::theme::{RgbaColor, ThemePalette};

impl SessionManager {
    pub fn feed_output(&self, id: Uuid, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let (bus, recorder, finished_blocks) = {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let bus = guard.bus.clone();
            let recorder = guard.recorder.clone();
            let mut finished = Vec::new();
            if let Some(session) = guard.sessions.get_mut(&id) {
                for ev in session.osc.feed_bytes(bytes) {
                    if let OscEvent::CommandFinished(block) = ev {
                        finished.push(block);
                    }
                }
                session.parser.advance(&mut session.term, bytes);
                session.generation = session.generation.wrapping_add(1);
                session.cached_snapshot = None;
            } else {
                return;
            }
            (bus, recorder, finished)
        };

        recorder.record_output(id, bytes);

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

    pub fn scroll_display(&self, id: Uuid, delta_lines: i32) {
        let bus = {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(session) = guard.sessions.get_mut(&id) {
                session.term.scroll_display(Scroll::Delta(delta_lines));
                session.generation = session.generation.wrapping_add(1);
                session.cached_snapshot = None;
                Some(guard.bus.clone())
            } else {
                None
            }
        };
        if let Some(bus) = bus {
            bus.emit(CoreEvent::SessionOutput {
                session_id: id,
                bytes: Vec::new(),
            });
        }
    }

    pub fn grid_dimensions(&self, id: Uuid) -> Option<(usize, usize)> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let session = guard.sessions.get(&id)?;
        Some((session.term.columns(), session.term.screen_lines()))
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

        let mut lines = Vec::with_capacity(end_row - start_row + 1);
        for row in start_row..=end_row {
            let line_idx = Line(row as i32 - display_offset);
            let col_start = if row == start_row {
                start_col.min(max_col)
            } else {
                0
            };
            let col_end = if row == end_row {
                end_col.min(max_col)
            } else {
                max_col
            };
            let mut text = String::new();
            if col_start <= col_end {
                for col in col_start..=col_end {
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
        let display_offset = grid.display_offset() as i32;

        let mut lines = Vec::with_capacity(rows);
        for row in 0..rows {
            let line_idx = Line(row as i32 - display_offset);
            let mut row_cells = Vec::with_capacity(cols);
            for col in 0..cols {
                let cell = &grid[line_idx][Column(col)];
                let mut fg = resolve_color(cell.fg, colors, palette, true);
                let mut bg = resolve_color(cell.bg, colors, palette, false);
                if cell.flags.contains(Flags::INVERSE) {
                    std::mem::swap(&mut fg, &mut bg);
                }
                row_cells.push(TerminalCellSnapshot {
                    ch: cell.c,
                    fg,
                    bg,
                    bold: cell.flags.contains(Flags::BOLD),
                    italic: cell.flags.contains(Flags::ITALIC),
                    underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
                });
            }
            lines.push(row_cells);
        }

        let cursor = grid.cursor.point;
        let max_col = cols.saturating_sub(1);
        let max_row = rows.saturating_sub(1) as i32;
        let cursor_col = cursor.column.0.min(max_col);
        let cursor_row = (cursor.line.0 + display_offset).clamp(0, max_row) as usize;

        let snap = Arc::new(TerminalGridSnapshot {
            cols,
            rows,
            cursor_col,
            cursor_row,
            lines,
        });
        session.cached_snapshot = Some((session.generation, palette_key, Arc::clone(&snap)));
        Some(snap)
    }

    pub fn snapshot_grid(&self, id: Uuid, palette: &ThemePalette) -> Option<TerminalGridSnapshot> {
        self.snapshot_grid_shared(id, palette)
            .map(|arc| (*arc).clone())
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
