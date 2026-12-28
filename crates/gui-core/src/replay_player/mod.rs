//! Timed asciicast v2 frame decoder and virtual terminal scrubber for Session Replay.
//!
//! Feeds timed `"o"` output frames into an embedded `alacritty_terminal::Term`
//! so the Replay workspace renders real ANSI colors, attributes, cursor state,
//! and forward/backward timeline scrubbing.

mod colors;

use std::fs;
use std::path::Path;

use alacritty_terminal::Term;
use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::Config;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::Processor;
use anyhow::{Context, Result};
use bayesian_ssh::services::ai::synthesis::{
    CastEventKind, parse_asciicast_v2, strip_ansi_escapes,
};
use serde::{Deserialize, Serialize};

use self::colors::resolve_color;
use crate::osc::{OscEvent, OscTracker};
use crate::terminal::{TerminalCellSnapshot, TerminalGridSnapshot};
use crate::theme::ThemePalette;

const DEFAULT_COLS: usize = 80;
const DEFAULT_ROWS: usize = 24;
const MIN_SPEED: f32 = 0.25;
const MAX_SPEED: f32 = 8.0;
const MAX_EXTRACTED_MARKERS: usize = 128;

/// Timeline bookmark extracted from asciicast `"m"` events, OSC 133 commands, or shell prompts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplayMarker {
    pub timestamp_secs: f64,
    pub label: String,
}

#[derive(Debug, Clone)]
struct OutputFrame {
    timestamp_secs: f64,
    data: String,
}

#[derive(Debug, Clone, Copy)]
struct ReplayTermSize {
    columns: usize,
    screen_lines: usize,
}

impl Dimensions for ReplayTermSize {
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

/// Virtual terminal asciicast v2 player supporting timed stepping and arbitrary seeking.
pub struct ReplayPlayer {
    loaded: bool,
    cols: usize,
    rows: usize,
    duration_secs: f64,
    current_time_secs: f64,
    speed: f32,
    frames: Vec<OutputFrame>,
    next_frame_idx: usize,
    markers: Vec<ReplayMarker>,
    term: Term<VoidListener>,
    parser: Processor,
}

impl Default for ReplayPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl ReplayPlayer {
    pub fn new() -> Self {
        let size = ReplayTermSize {
            columns: DEFAULT_COLS,
            screen_lines: DEFAULT_ROWS,
        };
        Self {
            loaded: false,
            cols: DEFAULT_COLS,
            rows: DEFAULT_ROWS,
            duration_secs: 0.0,
            current_time_secs: 0.0,
            speed: 1.0,
            frames: Vec::new(),
            next_frame_idx: 0,
            markers: Vec::new(),
            term: Term::new(Config::default(), &size, VoidListener),
            parser: Processor::new(),
        }
    }

    /// Loads an asciicast v2 `.cast` file from disk.
    pub fn load_cast(&mut self, path: &Path) -> Result<()> {
        let content = fs::read_to_string(path)
            .with_context(|| format!("failed to read asciicast recording {}", path.display()))?;
        self.load_cast_str(&content)
    }

    /// Parses an asciicast v2 recording string and resets playback to `t = 0.0`.
    pub fn load_cast_str(&mut self, content: &str) -> Result<()> {
        let recording = parse_asciicast_v2(content)?;
        let cols = usize::from(recording.header.width).max(20);
        let rows = usize::from(recording.header.height).max(5);

        let mut frames = Vec::new();
        let mut explicit_or_osc_markers = Vec::new();
        let mut prompt_markers = Vec::new();
        let mut osc = OscTracker::new();
        let mut max_ts = 0.0_f64;

        for ev in recording.events {
            let ts = if ev.timestamp.is_finite() && ev.timestamp > 0.0 {
                ev.timestamp
            } else {
                0.0
            };
            if ts > max_ts {
                max_ts = ts;
            }

            match ev.kind {
                CastEventKind::Output => {
                    for osc_ev in osc.feed_bytes(ev.data.as_bytes()) {
                        if let OscEvent::CommandStarted(cmd) = osc_ev {
                            let label = cmd.trim().to_string();
                            if !label.is_empty()
                                && explicit_or_osc_markers.len() < MAX_EXTRACTED_MARKERS
                            {
                                explicit_or_osc_markers.push(ReplayMarker {
                                    timestamp_secs: ts,
                                    label,
                                });
                            }
                        }
                    }

                    if prompt_markers.len() < MAX_EXTRACTED_MARKERS
                        && let Some(cmd) = extract_prompt_command(&ev.data)
                    {
                        prompt_markers.push(ReplayMarker {
                            timestamp_secs: ts,
                            label: cmd,
                        });
                    }

                    frames.push(OutputFrame {
                        timestamp_secs: ts,
                        data: ev.data,
                    });
                }
                CastEventKind::Other(ref kind) if kind == "m" => {
                    if explicit_or_osc_markers.len() < MAX_EXTRACTED_MARKERS {
                        let label = ev.data.trim();
                        explicit_or_osc_markers.push(ReplayMarker {
                            timestamp_secs: ts,
                            label: if label.is_empty() {
                                "Marker".to_string()
                            } else {
                                label.to_string()
                            },
                        });
                    }
                }
                CastEventKind::Input | CastEventKind::Other(_) => {}
            }
        }

        frames.sort_by(|a, b| a.timestamp_secs.total_cmp(&b.timestamp_secs));
        let mut markers = if !explicit_or_osc_markers.is_empty() {
            explicit_or_osc_markers
        } else {
            prompt_markers
        };
        markers.sort_by(|a, b| a.timestamp_secs.total_cmp(&b.timestamp_secs));

        self.cols = cols;
        self.rows = rows;
        self.duration_secs = max_ts;
        self.frames = frames;
        self.markers = markers;
        self.loaded = true;
        self.reset_term();
        Ok(())
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn duration_secs(&self) -> f64 {
        self.duration_secs
    }

    pub fn current_time_secs(&self) -> f64 {
        self.current_time_secs
    }

    pub fn progress_fraction(&self) -> f32 {
        if !self.loaded || self.duration_secs <= 0.0 {
            return 0.0;
        }
        (self.current_time_secs / self.duration_secs).clamp(0.0, 1.0) as f32
    }

    pub fn speed(&self) -> f32 {
        self.speed
    }

    pub fn set_speed(&mut self, speed: f32) {
        if speed.is_finite() {
            self.speed = speed.clamp(MIN_SPEED, MAX_SPEED);
        }
    }

    pub fn markers(&self) -> &[ReplayMarker] {
        &self.markers
    }

    /// Resets the virtual terminal to header dimensions and replays frames up to `fraction`.
    pub fn seek(&mut self, fraction: f32) {
        if !self.loaded {
            return;
        }
        let clamped = if fraction.is_finite() {
            fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let target_time = f64::from(clamped) * self.duration_secs;
        self.reset_term();
        self.current_time_secs = target_time;
        self.advance_frames_up_to(target_time);
    }

    /// Advances playback by `dt_secs * speed`, applying newly crossed frames.
    /// Returns `true` while further frames remain, or `false` once playback reaches the end.
    pub fn step(&mut self, dt_secs: f64) -> bool {
        if !self.loaded {
            return false;
        }
        let delta = if dt_secs.is_finite() && dt_secs > 0.0 {
            dt_secs * f64::from(self.speed)
        } else {
            0.0
        };
        self.current_time_secs = (self.current_time_secs + delta).min(self.duration_secs);
        self.advance_frames_up_to(self.current_time_secs);
        self.next_frame_idx < self.frames.len()
    }

    /// Captures the current virtual terminal grid with full ANSI color and attribute resolution.
    pub fn snapshot_grid(&self, palette: &ThemePalette) -> TerminalGridSnapshot {
        let grid = self.term.grid();
        let colors = self.term.colors();
        let cols = grid.columns();
        let rows = grid.screen_lines();

        let mut lines = Vec::with_capacity(rows);
        for row in 0..rows {
            let line_idx = Line(row as i32);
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
                    dim: cell.flags.contains(Flags::DIM),
                    strikeout: cell.flags.contains(Flags::STRIKEOUT),
                    wide_spacer: cell
                        .flags
                        .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER),
                    hyperlink: None,
                });
            }
            lines.push(row_cells);
        }

        let cursor = grid.cursor.point;
        let max_col = cols.saturating_sub(1);
        let max_row = rows.saturating_sub(1) as i32;
        let cursor_col = cursor.column.0.min(max_col);
        let cursor_row = cursor.line.0.clamp(0, max_row) as usize;

        TerminalGridSnapshot {
            cols,
            rows,
            cursor_col,
            cursor_row,
            display_offset: grid.display_offset(),
            history_size: grid.history_size(),
            show_cursor: true,
            cursor_shape: crate::terminal::TerminalCursorShape::Block,
            modes: crate::terminal::TerminalModeFlags::default(),
            lines,
        }
    }

    /// Extracts visible terminal screen rows as trimmed plain text.
    pub fn plain_text_lines(&self) -> Vec<String> {
        let grid = self.term.grid();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        let mut out = Vec::with_capacity(rows);
        for row in 0..rows {
            let line_idx = Line(row as i32);
            let mut line = String::with_capacity(cols);
            for col in 0..cols {
                let cell = &grid[line_idx][Column(col)];
                if !cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    line.push(cell.c);
                }
            }
            out.push(line.trim_end_matches(' ').to_string());
        }
        out
    }

    fn reset_term(&mut self) {
        let size = ReplayTermSize {
            columns: self.cols,
            screen_lines: self.rows,
        };
        self.term = Term::new(Config::default(), &size, VoidListener);
        self.parser = Processor::new();
        self.current_time_secs = 0.0;
        self.next_frame_idx = 0;
    }

    fn advance_frames_up_to(&mut self, target_time: f64) {
        while self.next_frame_idx < self.frames.len()
            && self.frames[self.next_frame_idx].timestamp_secs <= target_time
        {
            let bytes = self.frames[self.next_frame_idx].data.as_bytes();
            self.parser.advance(&mut self.term, bytes);
            self.next_frame_idx += 1;
        }
    }
}

fn extract_prompt_command(raw_chunk: &str) -> Option<String> {
    let clean = strip_ansi_escapes(raw_chunk);
    for line in clean.lines() {
        let trimmed = line.trim();
        for sep in ["$ ", "# "] {
            if let Some((_, after)) = trimmed.split_once(sep) {
                let cmd = after.trim();
                if cmd.len() >= 2 && !cmd.starts_with('-') {
                    return Some(cmd.to_string());
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeId;

    const SAMPLE_CAST: &str = r#"{"version": 2, "width": 60, "height": 10, "timestamp": 1700000000}
[0.5, "o", "\u001b[1;32mSTEP1\u001b[0m\r\n"]
[1.0, "m", "deploy-check"]
[2.0, "o", "\u001b]133;A\u0007\u001b]133;B\u0007kubectl get pods\u001b]133;C\u0007STEP2\r\n"]
[4.0, "o", "DONE\r\n"]
"#;

    #[test]
    fn parses_cast_and_extracts_explicit_and_osc133_markers() {
        let mut player = ReplayPlayer::new();
        assert!(!player.is_loaded());
        player.load_cast_str(SAMPLE_CAST).expect("load ok");
        assert!(player.is_loaded());
        assert!((player.duration_secs() - 4.0).abs() < 1e-6);
        assert_eq!(player.markers().len(), 2);
        assert_eq!(player.markers()[0].label, "deploy-check");
        assert!((player.markers()[0].timestamp_secs - 1.0).abs() < 1e-6);
        assert_eq!(player.markers()[1].label, "kubectl get pods");

        assert!(
            player
                .load_cast_str(r#"{"version": 1, "width": 80, "height": 24}"#)
                .is_err()
        );
    }

    #[test]
    fn step_progression_speed_and_seek_forward_backward() {
        let mut player = ReplayPlayer::new();
        player.load_cast_str(SAMPLE_CAST).expect("load ok");
        player.set_speed(2.0);
        assert!((player.speed() - 2.0).abs() < 1e-6);

        assert!(player.step(0.3));
        let lines = player.plain_text_lines();
        assert_eq!(lines[0], "STEP1");
        assert_eq!(lines[1], "");

        assert!(!player.step(5.0));
        assert!((player.progress_fraction() - 1.0).abs() < 1e-4);
        assert!(player.plain_text_lines().iter().any(|l| l.contains("DONE")));

        player.seek(0.25);
        assert!((player.current_time_secs() - 1.0).abs() < 1e-6);
        let rewound = player.plain_text_lines();
        assert_eq!(rewound[0], "STEP1");
        assert!(!rewound.iter().any(|l| l.contains("STEP2")));
        assert!(!rewound.iter().any(|l| l.contains("DONE")));
    }

    #[test]
    fn grid_snapshot_resolves_ansi_bold_and_theme_colors() {
        let mut player = ReplayPlayer::new();
        player.load_cast_str(SAMPLE_CAST).expect("load ok");
        player.seek(0.25);

        let palette = ThemeId::AetherNight.palette();
        let snap = player.snapshot_grid(&palette);
        assert_eq!(snap.cols, 60);
        assert_eq!(snap.rows, 10);
        assert_eq!(snap.lines[0][0].ch, 'S');
        assert!(snap.lines[0][0].bold);
        assert_eq!(snap.lines[0][0].fg, palette.status_ok);
    }
}
