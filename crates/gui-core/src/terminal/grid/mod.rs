mod color;
mod search;
mod snapshot;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use alacritty_terminal::grid::{Dimensions, Scroll};
use anyhow::{Result, anyhow};
use base64::Engine as _;
use portable_pty::PtySize;
use uuid::Uuid;

use self::color::mode_flags_from_term_mode;
use super::listener::TermSideEffect;
use super::{
    GridPoint, SessionEntry, SessionManager, SessionState, TermSize, TerminalModeFlags,
    TerminalSessionSummary,
};
use crate::events::CoreEvent;
use crate::osc::OscEvent;

const BRACKETED_PASTE_START: &str = "\x1b[200~";
const BRACKETED_PASTE_END: &str = "\x1b[201~";

fn summary_from_state(s: &SessionState) -> TerminalSessionSummary {
    TerminalSessionSummary {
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
    }
}

impl SessionManager {
    pub fn feed_output(&self, id: Uuid, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let Some(entry) = self.get_entry(id) else {
            return;
        };

        let (finished_blocks, side_effects, should_emit_output) = {
            let mut guard = entry
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let session = &mut *guard;
            let mut finished = Vec::new();
            for ev in session.osc.feed_bytes(bytes) {
                if let OscEvent::CommandFinished(block) = ev {
                    finished.push(block);
                }
            }
            session.parser.advance(&mut session.term, bytes);
            session.generation = session.generation.wrapping_add(1);
            session.cached_snapshot = None;

            let effects = {
                let mut queue = session
                    .side_effects
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                std::mem::take(&mut *queue)
            };
            // Apply title updates within the same per-session lock acquisition.
            for effect in &effects {
                if let TermSideEffect::Title(title) = effect
                    && !title.is_empty()
                {
                    session.title.clone_from(title);
                }
            }
            let should_emit = !entry.output_pending.swap(true, Ordering::AcqRel);
            (finished, effects, should_emit)
        };

        let bus = &self.inner.bus;
        self.recorder().record_output(id, bytes);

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

        // Coalesce burst dirty-signals while a prior SessionOutput notification is still pending.
        if should_emit_output {
            bus.emit(CoreEvent::SessionOutput {
                session_id: id,
                bytes: Vec::new(),
            });
        }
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
        let entry = self
            .get_entry(id)
            .ok_or_else(|| anyhow!("session {id} not found"))?;
        {
            let mut guard = entry
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let session = &mut *guard;
            session.term.resize(TermSize {
                columns: safe_cols as usize,
                screen_lines: safe_rows as usize,
            });
            session.generation = session.generation.wrapping_add(1);
            session.cached_snapshot = None;
        }
        if let Some(ref pty_master) = entry.pty_master {
            let master = pty_master
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            master.resize(PtySize {
                rows: safe_rows,
                cols: safe_cols,
                pixel_width: 0,
                pixel_height: 0,
            })?;
        }
        Ok(())
    }

    pub fn mode_flags(&self, id: Uuid) -> TerminalModeFlags {
        let Some(entry) = self.get_entry(id) else {
            return TerminalModeFlags::default();
        };
        let session = entry
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        mode_flags_from_term_mode(*session.term.mode())
    }

    /// Reads the current scrollback display offset without cloning or snapshotting the grid.
    pub fn display_offset(&self, id: Uuid) -> usize {
        let Some(entry) = self.get_entry(id) else {
            return 0;
        };
        entry
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .term
            .grid()
            .display_offset()
    }

    /// Returns metadata for a single session without locking or cloning all sessions.
    pub fn session_summary(&self, id: Uuid) -> Option<TerminalSessionSummary> {
        let entry = self.get_entry(id)?;
        let session = entry
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Some(summary_from_state(&session))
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
        let Some(entry) = self.get_entry(id) else {
            return;
        };
        let should_emit = {
            let mut guard = entry
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let session = &mut *guard;
            let current = session.term.grid().display_offset();
            let target = offset.min(session.term.grid().history_size());
            if target == current {
                return;
            }
            let delta = target as i32 - current as i32;
            session.term.scroll_display(Scroll::Delta(delta));
            session.generation = session.generation.wrapping_add(1);
            session.cached_snapshot = None;
            !entry.output_pending.swap(true, Ordering::AcqRel)
        };
        if should_emit {
            self.inner.bus.emit(CoreEvent::SessionOutput {
                session_id: id,
                bytes: Vec::new(),
            });
        }
    }

    pub fn scroll_to_line(&self, id: Uuid, line: i32) {
        let Some(entry) = self.get_entry(id) else {
            return;
        };
        let target_offset = {
            let session = entry
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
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
        let Some(entry) = self.get_entry(id) else {
            return;
        };
        let should_emit = {
            let mut guard = entry
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let session = &mut *guard;
            session.term.grid_mut().clear_history();
            session.generation = session.generation.wrapping_add(1);
            session.cached_snapshot = None;
            !entry.output_pending.swap(true, Ordering::AcqRel)
        };
        if should_emit {
            self.inner.bus.emit(CoreEvent::SessionOutput {
                session_id: id,
                bytes: Vec::new(),
            });
        }
    }

    fn apply_scroll(&self, id: Uuid, scroll: Scroll, always_emit: bool) {
        let Some(entry) = self.get_entry(id) else {
            return;
        };
        let should_emit = {
            let mut guard = entry
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let session = &mut *guard;
            let prev = session.term.grid().display_offset();
            session.term.scroll_display(scroll);
            let next = session.term.grid().display_offset();
            if !always_emit && prev == next {
                return;
            }
            session.generation = session.generation.wrapping_add(1);
            session.cached_snapshot = None;
            !entry.output_pending.swap(true, Ordering::AcqRel)
        };
        if should_emit {
            self.inner.bus.emit(CoreEvent::SessionOutput {
                session_id: id,
                bytes: Vec::new(),
            });
        }
    }

    pub fn grid_dimensions(&self, id: Uuid) -> Option<(usize, usize)> {
        let entry = self.get_entry(id)?;
        let session = entry
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Some((session.term.columns(), session.term.screen_lines()))
    }

    pub fn viewport_to_grid_point(&self, id: Uuid, col: usize, row: usize) -> Option<GridPoint> {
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
        let clamped_col = col.min(cols.saturating_sub(1));
        let clamped_row = row.min(rows.saturating_sub(1));
        let line = clamped_row as i32 - grid.display_offset() as i32;
        Some(GridPoint {
            line,
            col: clamped_col,
        })
    }

    pub fn grid_point_to_viewport(&self, id: Uuid, point: GridPoint) -> Option<(usize, usize)> {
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
        let viewport_row = point.line.saturating_add(grid.display_offset() as i32);
        if viewport_row < 0 || viewport_row >= rows as i32 {
            return None;
        }
        Some((point.col.min(cols.saturating_sub(1)), viewport_row as usize))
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
        let entries: Vec<Arc<SessionEntry>> = {
            let guard = self
                .inner
                .registry
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard
                .order
                .iter()
                .filter_map(|id| guard.sessions.get(id).cloned())
                .collect()
        };
        entries
            .into_iter()
            .map(|entry| {
                let s = entry
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                summary_from_state(&s)
            })
            .collect()
    }

    /// Records which workspace environment spawned `id` so cross-workspace sessions stay identifiable.
    pub fn set_session_workspace(&self, id: Uuid, workspace: impl Into<String>) {
        if let Some(entry) = self.get_entry(id) {
            let mut guard = entry
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let session = &mut *guard;
            session.workspace = workspace.into();
        }
    }

    /// Closes all sessions whose origin workspace differs from `active_workspace`, returning closed IDs.
    pub fn close_sessions_outside_workspace(&self, active_workspace: &str) -> Vec<Uuid> {
        let candidates: Vec<(Uuid, Arc<SessionEntry>)> = {
            let guard = self
                .inner
                .registry
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard
                .order
                .iter()
                .filter_map(|id| guard.sessions.get(id).cloned().map(|e| (*id, e)))
                .collect()
        };
        let foreign_ids: Vec<Uuid> = candidates
            .into_iter()
            .filter_map(|(id, entry)| {
                let is_foreign = entry
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .workspace
                    != active_workspace;
                is_foreign.then_some(id)
            })
            .collect();
        for id in &foreign_ids {
            self.close_session(*id);
        }
        foreign_ids
    }

    pub fn set_popped_out(&self, id: Uuid, popped: bool) {
        if let Some(entry) = self.get_entry(id) {
            let mut guard = entry
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let session = &mut *guard;
            session.popped_out = popped;
        }
    }
}
