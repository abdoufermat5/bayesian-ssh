use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::thread;

use alacritty_terminal::Term;
use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::Config;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor};
use anyhow::{Context, Result, anyhow};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::events::{CoreEvent, EventBus, PqcBadge};
use crate::osc::{CommandBlock, OscEvent, OscProgress, OscTracker};
use crate::theme::{RgbaColor, ThemePalette};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalCellSnapshot {
    pub ch: char,
    pub fg: RgbaColor,
    pub bg: RgbaColor,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalGridSnapshot {
    pub cols: usize,
    pub rows: usize,
    pub cursor_col: usize,
    pub cursor_row: usize,
    pub lines: Vec<Vec<TerminalCellSnapshot>>,
}

#[derive(Debug, Clone, Copy)]
struct TermSize {
    columns: usize,
    screen_lines: usize,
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

struct PtyHandle {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
}

/// Lightweight cache key distinguishing active theme palettes for snapshot reuse.
type ThemePaletteKey = (RgbaColor, RgbaColor, RgbaColor);

#[inline]
fn palette_cache_key(palette: &ThemePalette) -> ThemePaletteKey {
    (palette.bg_base, palette.text_primary, palette.accent_sage)
}

struct SessionState {
    id: Uuid,
    title: String,
    host_uri: String,
    workspace: String,
    pqc: PqcBadge,
    is_prod: bool,
    popped_out: bool,
    mux_attached: bool,
    term: Term<VoidListener>,
    parser: Processor,
    osc: OscTracker,
    pty: Option<PtyHandle>,
    generation: u64,
    cached_snapshot: Option<(u64, ThemePaletteKey, Arc<TerminalGridSnapshot>)>,
}

struct ManagerInner {
    bus: EventBus,
    order: Vec<Uuid>,
    sessions: HashMap<Uuid, SessionState>,
}

#[derive(Clone)]
pub struct SessionManager {
    inner: Arc<Mutex<ManagerInner>>,
}

impl SessionManager {
    pub fn new(bus: EventBus) -> Self {
        Self {
            inner: Arc::new(Mutex::new(ManagerInner {
                bus,
                order: Vec::new(),
                sessions: HashMap::new(),
            })),
        }
    }

    pub fn open_local_shell(&self, title: String, cols: u16, rows: u16) -> Result<Uuid> {
        let safe_cols = cols.max(20);
        let safe_rows = rows.max(5);
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: safe_rows,
                cols: safe_cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("failed to open local PTY")?;

        let shell = std::env::var("SHELL").unwrap_or_else(|_| {
            if cfg!(windows) {
                "powershell.exe".to_string()
            } else {
                "/bin/sh".to_string()
            }
        });
        let mut cmd = CommandBuilder::new(shell);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");

        let child = pair
            .slave
            .spawn_command(cmd)
            .context("failed to spawn shell inside PTY")?;
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .context("failed to clone PTY reader")?;
        let writer = pair
            .master
            .take_writer()
            .context("failed to acquire PTY writer")?;

        let id = Uuid::new_v4();
        let size = TermSize {
            columns: safe_cols as usize,
            screen_lines: safe_rows as usize,
        };
        let state = SessionState {
            id,
            title,
            host_uri: "local://shell".to_string(),
            workspace: "default".to_string(),
            pqc: PqcBadge::PostQuantum {
                algorithm: "local-pty".to_string(),
            },
            is_prod: false,
            popped_out: false,
            mux_attached: false,
            term: Term::new(Config::default(), &size, VoidListener),
            parser: Processor::new(),
            osc: OscTracker::new(),
            pty: Some(PtyHandle {
                master: pair.master,
                writer,
                child,
            }),
            generation: 1,
            cached_snapshot: None,
        };

        let bus = {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.order.push(id);
            guard.sessions.insert(id, state);
            guard.bus.clone()
        };

        let manager = self.clone();
        thread::Builder::new()
            .name(format!("bssh-pty-{id}"))
            .spawn(move || {
                let mut buf = [0u8; 8192];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => manager.feed_output(id, &buf[..n]),
                        Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                let exit_code = {
                    let mut guard = manager
                        .inner
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    guard
                        .sessions
                        .get_mut(&id)
                        .and_then(|s| s.pty.as_mut())
                        .and_then(|pty| pty.child.wait().ok())
                        .map(|status| status.exit_code() as i32)
                };
                bus.emit(CoreEvent::SessionExited {
                    session_id: id,
                    exit_code,
                });
            })
            .context("failed to spawn PTY reader thread")?;

        Ok(id)
    }

    /// Spawns a local PTY running `ssh` to a remote target (`user@host`, optional port).
    #[expect(
        clippy::too_many_arguments,
        reason = "mirrors open_virtual_session parameters for direct SSH launch"
    )]
    pub fn open_ssh_session(
        &self,
        title: String,
        host_uri: String,
        ssh_destination: &str,
        port: Option<u16>,
        jump_host: Option<&str>,
        pqc: PqcBadge,
        is_prod: bool,
        cols: u16,
        rows: u16,
    ) -> Result<Uuid> {
        let safe_cols = cols.max(20);
        let safe_rows = rows.max(5);
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: safe_rows,
                cols: safe_cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("failed to open SSH PTY")?;

        let mut cmd = CommandBuilder::new("ssh");
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        if let Some(p) = port {
            cmd.arg("-p");
            cmd.arg(p.to_string());
        }
        if let Some(jump) = jump_host.map(str::trim).filter(|j| !j.is_empty()) {
            cmd.arg("-J");
            cmd.arg(jump);
        }
        cmd.arg(ssh_destination);

        let child = pair
            .slave
            .spawn_command(cmd)
            .context("failed to spawn ssh inside PTY")?;
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .context("failed to clone SSH PTY reader")?;
        let writer = pair
            .master
            .take_writer()
            .context("failed to acquire SSH PTY writer")?;

        let id = Uuid::new_v4();
        let size = TermSize {
            columns: safe_cols as usize,
            screen_lines: safe_rows as usize,
        };
        let state = SessionState {
            id,
            title,
            host_uri,
            workspace: "default".to_string(),
            pqc,
            is_prod,
            popped_out: false,
            mux_attached: false,
            term: Term::new(Config::default(), &size, VoidListener),
            parser: Processor::new(),
            osc: OscTracker::new(),
            pty: Some(PtyHandle {
                master: pair.master,
                writer,
                child,
            }),
            generation: 1,
            cached_snapshot: None,
        };

        let bus = {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.order.push(id);
            guard.sessions.insert(id, state);
            guard.bus.clone()
        };

        let manager = self.clone();
        thread::Builder::new()
            .name(format!("bssh-ssh-pty-{id}"))
            .spawn(move || {
                let mut buf = [0u8; 8192];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => manager.feed_output(id, &buf[..n]),
                        Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                let exit_code = {
                    let mut guard = manager
                        .inner
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    guard
                        .sessions
                        .get_mut(&id)
                        .and_then(|s| s.pty.as_mut())
                        .and_then(|pty| pty.child.wait().ok())
                        .map(|status| status.exit_code() as i32)
                };
                bus.emit(CoreEvent::SessionExited {
                    session_id: id,
                    exit_code,
                });
            })
            .context("failed to spawn SSH PTY reader thread")?;

        Ok(id)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "public contract signature shared with gui-gpui"
    )]
    pub fn open_virtual_session(
        &self,
        title: String,
        host_uri: String,
        pqc: PqcBadge,
        is_prod: bool,
        cols: u16,
        rows: u16,
        initial_banner: &str,
    ) -> Uuid {
        let id = Uuid::new_v4();
        let size = TermSize {
            columns: cols.max(20) as usize,
            screen_lines: rows.max(5) as usize,
        };
        let mut state = SessionState {
            id,
            title,
            host_uri,
            workspace: "default".to_string(),
            pqc,
            is_prod,
            popped_out: false,
            mux_attached: true,
            term: Term::new(Config::default(), &size, VoidListener),
            parser: Processor::new(),
            osc: OscTracker::new(),
            pty: None,
            generation: 1,
            cached_snapshot: None,
        };
        if !initial_banner.is_empty() {
            let bytes = initial_banner.as_bytes();
            let _ = state.osc.feed_bytes(bytes);
            state.parser.advance(&mut state.term, bytes);
        }

        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.order.push(id);
        guard.sessions.insert(id, state);
        id
    }

    pub fn feed_output(&self, id: Uuid, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let (bus, finished_blocks) = {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let bus = guard.bus.clone();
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
            (bus, finished)
        };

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

    pub fn write_input(&self, id: Uuid, bytes: &[u8]) -> Result<()> {
        let mut is_virtual = false;
        {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let session = guard
                .sessions
                .get_mut(&id)
                .ok_or_else(|| anyhow!("session {id} not found"))?;
            if let Some(pty) = session.pty.as_mut() {
                pty.writer.write_all(bytes)?;
                pty.writer.flush()?;
            } else {
                is_virtual = true;
            }
        }
        if is_virtual {
            self.feed_output(id, bytes);
        }
        Ok(())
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

    pub fn close_session(&self, id: Uuid) {
        let removed = {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.order.retain(|sid| *sid != id);
            guard.sessions.remove(&id)
        };
        if let Some(mut session) = removed
            && let Some(mut pty) = session.pty.take()
        {
            let _ = pty.child.kill();
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeId;

    #[test]
    fn virtual_session_renders_ansi_resizes_and_tracks_osc133() {
        let bus = EventBus::new();
        let mgr = SessionManager::new(bus);
        let id = mgr.open_virtual_session(
            "prod-db-01".into(),
            "ssh://pg@prod-db-01:22".into(),
            PqcBadge::PostQuantum {
                algorithm: "mlkem768x25519-sha256".into(),
            },
            true,
            80,
            24,
            "\x1b[1mREADY\x1b[0m\r\n",
        );

        let palette = ThemeId::AetherNight.palette();
        let snap = mgr.snapshot_grid(id, &palette).expect("snapshot exists");
        assert_eq!(snap.cols, 80);
        assert_eq!(snap.rows, 24);
        assert_eq!(snap.lines[0][0].ch, 'R');
        assert!(snap.lines[0][0].bold);
        assert_eq!(snap.lines[0][4].ch, 'Y');

        mgr.feed_output(
            id,
            b"\x1b]7;file://prod-db-01/var/lib/postgresql\x07\x1b]133;A\x07\x1b]133;B\x07pg_ctl status\x1b]133;C\x07no server running\n\x1b]133;D;3\x07",
        );
        mgr.resize(id, 100, 30).expect("resize ok");

        let resized = mgr.snapshot_grid(id, &palette).expect("resized snapshot");
        assert_eq!(resized.cols, 100);
        assert_eq!(resized.rows, 30);

        let sessions = mgr.list_sessions();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].cwd.as_deref(), Some("/var/lib/postgresql"));
        let err = sessions[0].last_error_block.as_ref().expect("error block");
        assert_eq!(err.command, "pg_ctl status");
        assert_eq!(err.exit_code, Some(3));
    }

    #[test]
    fn scroll_display_and_extract_text() {
        let bus = EventBus::new();
        let mut rx = bus.subscribe();
        let mgr = SessionManager::new(bus);
        let id = mgr.open_virtual_session(
            "scroll-test".into(),
            "local://shell".into(),
            PqcBadge::Unknown,
            false,
            40,
            5,
            "line-00\r\nline-01\r\nline-02\r\nline-03\r\nline-04\r\nline-05\r\nline-06\r\nline-07",
        );

        assert_eq!(mgr.grid_dimensions(id), Some((40, 5)));

        // Live viewport shows the last 5 lines: line-03 .. line-07.
        let extracted = mgr.extract_text(id, (0, 0), (6, 1));
        assert_eq!(extracted, "line-03\nline-04");
        // Reversed coordinates should normalize identically.
        let reversed = mgr.extract_text(id, (6, 1), (0, 0));
        assert_eq!(reversed, "line-03\nline-04");

        // Scroll up 3 lines into scrollback history so line-00 becomes visible at row 0.
        mgr.scroll_display(id, 3);
        let event = rx.try_recv().expect("scroll emits session output event");
        assert!(matches!(
            event,
            CoreEvent::SessionOutput { session_id, bytes } if session_id == id && bytes.is_empty()
        ));

        let palette = ThemeId::AetherNight.palette();
        let scrolled = mgr.snapshot_grid(id, &palette).expect("scrolled snapshot");
        let first_row: String = scrolled.lines[0].iter().map(|c| c.ch).collect();
        assert!(first_row.starts_with("line-00"), "got: {first_row:?}");
        assert_eq!(mgr.extract_text(id, (0, 0), (6, 0)), "line-00");
    }

    #[test]
    fn snapshot_grid_shared_reuses_arc_and_invalidates_on_mutations() {
        let bus = EventBus::new();
        let mgr = SessionManager::new(bus);
        let id = mgr.open_virtual_session(
            "cache-test".into(),
            "local://shell".into(),
            PqcBadge::Unknown,
            false,
            80,
            24,
            "initial output\r\n",
        );

        let dark = ThemeId::AetherNight.palette();
        let light = ThemeId::AtelierPorcelain.palette();

        let snap_a = mgr.snapshot_grid_shared(id, &dark).expect("snap a");
        let snap_b = mgr.snapshot_grid_shared(id, &dark).expect("snap b");
        assert!(
            Arc::ptr_eq(&snap_a, &snap_b),
            "unchanged grid with same theme must hit O(1) Arc cache"
        );

        // Theme change invalidates cache.
        let snap_light = mgr.snapshot_grid_shared(id, &light).expect("snap light");
        assert!(!Arc::ptr_eq(&snap_a, &snap_light));

        // PTY output invalidates cache.
        let snap_dark_again = mgr.snapshot_grid_shared(id, &dark).expect("snap dark");
        mgr.feed_output(id, b"more text\r\n");
        let snap_after_output = mgr
            .snapshot_grid_shared(id, &dark)
            .expect("snap after feed");
        assert!(!Arc::ptr_eq(&snap_dark_again, &snap_after_output));

        // Resize invalidates cache.
        mgr.resize(id, 100, 30).expect("resize");
        let snap_after_resize = mgr
            .snapshot_grid_shared(id, &dark)
            .expect("snap after resize");
        assert!(!Arc::ptr_eq(&snap_after_output, &snap_after_resize));
        assert_eq!((snap_after_resize.cols, snap_after_resize.rows), (100, 30));
    }

    #[test]
    #[ignore = "manual performance benchmark"]
    fn perf_snapshot_and_feed_baseline() {
        use std::time::Instant;

        let bus = EventBus::new();
        let _rx = bus.subscribe();
        let mgr = SessionManager::new(bus);
        let mut banner = String::new();
        for i in 0..40 {
            banner.push_str(&format!(
                "\x1b[32mops@prod-api-01\x1b[0m \x1b[36m/srv/bssh\x1b[0m row-{i:02} mlkem768x25519-sha256 OK 0 14ms\r\n"
            ));
        }
        let id = mgr.open_virtual_session(
            "bench".into(),
            "ssh://ops@prod-api-01:22".into(),
            PqcBadge::PostQuantum {
                algorithm: "mlkem768x25519-sha256".into(),
            },
            true,
            120,
            40,
            &banner,
        );
        let palette = ThemeId::AetherNight.palette();

        // Measure 500 consecutive unchanged-grid snapshots via generation-cached shared API.
        let t0 = Instant::now();
        let mut checksum = 0usize;
        for _ in 0..500 {
            let snap = mgr.snapshot_grid_shared(id, &palette).expect("snap");
            checksum = checksum.wrapping_add(snap.lines.len() + snap.cursor_col);
        }
        let snap_us = t0.elapsed().as_micros();

        // Measure 2,000 PTY output chunks fed through feed_output (high-volume terminal stream).
        let chunk = b"\x1b[32m2026-12-27 INFO\x1b[0m bssh-gateway pod=7d9f8c status=Running latency=1.4ms\r\n";
        let t1 = Instant::now();
        for _ in 0..2_000 {
            mgr.feed_output(id, chunk);
        }
        let feed_us = t1.elapsed().as_micros();

        // Measure 1,000 list_sessions calls.
        let t2 = Instant::now();
        for _ in 0..1_000 {
            let s = mgr.list_sessions();
            checksum = checksum.wrapping_add(s.len());
        }
        let list_us = t2.elapsed().as_micros();

        eprintln!(
            "PERF_RESULT snapshot_500_us={snap_us} ({:.2} us/frame) feed_2000_us={feed_us} ({:.2} us/chunk) list_1000_us={list_us} checksum={checksum}",
            snap_us as f64 / 500.0,
            feed_us as f64 / 2000.0,
        );
    }
}
