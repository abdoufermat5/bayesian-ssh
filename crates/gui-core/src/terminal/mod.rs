mod grid;
mod hyperlinks;
mod listener;
mod pty;
#[cfg(test)]
mod tests;

pub use hyperlinks::detect_row_urls;

use std::collections::HashMap;
use std::io::Write;
use std::sync::{Arc, Mutex};

use alacritty_terminal::Term;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::vte::ansi::Processor;
use portable_pty::{Child, MasterPty};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use self::listener::{SessionEventListener, TermSideEffect};
use crate::events::EventBus;
use crate::events::PqcBadge;
use crate::osc::{CommandBlock, OscProgress, OscTracker};
use crate::recorder::LiveSessionRecorder;
use crate::theme::{RgbaColor, ThemePalette};

pub(super) const DEFAULT_SCROLLBACK_LINES: usize = 5_000;
pub(super) const MIN_SCROLLBACK_LINES: usize = 100;
pub(super) const MAX_SCROLLBACK_LINES: usize = 100_000;

/// Grid-absolute coordinate (`line` may be negative inside scrollback history).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GridPoint {
    pub line: i32,
    pub col: usize,
}

/// A search match within the terminal grid or scrollback history (`start_col..end_col` half-open).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSearchMatch {
    pub line: i32,
    pub start_col: usize,
    pub end_col: usize,
}

/// Snapshot of active terminal emulation modes relevant to input and rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TerminalModeFlags {
    pub bracketed_paste: bool,
    pub app_cursor: bool,
    pub mouse_mode: bool,
    pub sgr_mouse: bool,
    pub alt_screen: bool,
    pub show_cursor: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TerminalCursorShape {
    #[default]
    Block,
    Beam,
    Underline,
    HollowBlock,
    Hidden,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSessionSummary {
    pub id: Uuid,
    pub title: String,
    pub host_uri: String,
    pub workspace: String,
    pub pqc: PqcBadge,
    pub cwd: Option<String>,
    pub progress: OscProgress,
    pub is_prod: bool,
    pub popped_out: bool,
    pub mux_attached: bool,
    pub last_error_block: Option<CommandBlock>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalCellSnapshot {
    pub ch: char,
    pub fg: RgbaColor,
    pub bg: RgbaColor,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub dim: bool,
    pub strikeout: bool,
    pub wide_spacer: bool,
    pub hyperlink: Option<Arc<str>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalGridSnapshot {
    pub cols: usize,
    pub rows: usize,
    pub cursor_col: usize,
    pub cursor_row: usize,
    pub display_offset: usize,
    pub history_size: usize,
    pub show_cursor: bool,
    pub cursor_shape: TerminalCursorShape,
    pub modes: TerminalModeFlags,
    pub lines: Vec<Vec<TerminalCellSnapshot>>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct TermSize {
    pub(super) columns: usize,
    pub(super) screen_lines: usize,
}

impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.screen_lines
    }

    fn screen_lines(&self) -> usize {
        self.screen_lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

pub(super) struct PtyHandle {
    pub(super) master: Box<dyn MasterPty + Send>,
    pub(super) writer: Box<dyn Write + Send>,
    pub(super) child: Box<dyn Child + Send + Sync>,
}

/// Lightweight cache key distinguishing active theme palettes for snapshot reuse.
pub(super) type ThemePaletteKey = (RgbaColor, RgbaColor, RgbaColor);

#[inline]
pub(super) fn palette_cache_key(palette: &ThemePalette) -> ThemePaletteKey {
    (palette.bg_base, palette.text_primary, palette.accent_sage)
}

pub(super) struct SessionState {
    pub(super) id: Uuid,
    pub(super) title: String,
    pub(super) host_uri: String,
    pub(super) workspace: String,
    pub(super) pqc: PqcBadge,
    pub(super) is_prod: bool,
    pub(super) popped_out: bool,
    pub(super) mux_attached: bool,
    pub(super) term: Term<SessionEventListener>,
    pub(super) side_effects: Arc<Mutex<Vec<TermSideEffect>>>,
    pub(super) parser: Processor,
    pub(super) osc: OscTracker,
    pub(super) pty: Option<PtyHandle>,
    pub(super) generation: u64,
    pub(super) cached_snapshot: Option<(u64, ThemePaletteKey, Arc<TerminalGridSnapshot>)>,
}

pub(super) struct ManagerInner {
    pub(super) bus: EventBus,
    pub(super) order: Vec<Uuid>,
    pub(super) sessions: HashMap<Uuid, SessionState>,
    pub(super) recorder: LiveSessionRecorder,
    pub(super) default_scrollback: usize,
}

#[derive(Clone)]
pub struct SessionManager {
    pub(super) inner: Arc<Mutex<ManagerInner>>,
}

impl SessionManager {
    pub fn new(bus: EventBus) -> Self {
        Self {
            inner: Arc::new(Mutex::new(ManagerInner {
                bus,
                order: Vec::new(),
                sessions: HashMap::new(),
                recorder: LiveSessionRecorder::new(),
                default_scrollback: DEFAULT_SCROLLBACK_LINES,
            })),
        }
    }

    pub fn set_recorder(&self, recorder: LiveSessionRecorder) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.recorder = recorder;
    }
}
