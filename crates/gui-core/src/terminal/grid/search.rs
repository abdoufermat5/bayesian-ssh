use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use regex::RegexBuilder;
use uuid::Uuid;

use super::snapshot::map_char_span_to_cols;
use crate::osc::CommandBlock;
use crate::terminal::{SessionManager, TerminalSearchMatch};

const SEARCH_REGEX_SIZE_LIMIT: usize = 1 << 20;

impl SessionManager {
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
