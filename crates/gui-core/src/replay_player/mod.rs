//! Timed asciicast v2 frame decoder and virtual terminal scrubber for Session Replay.
//!
//! Feeds timed `"o"` output frames into an embedded `alacritty_terminal::Term`
//! so the Replay workspace renders real ANSI colors, attributes, cursor state,
//! and forward/backward timeline scrubbing.

mod colors;

use std::fs::{self, File};
use std::io::{BufRead, BufReader};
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
/// Maximum plausible single recording duration (30 days); rejects epoch-timestamp corruption.
const MAX_SANE_DURATION_SECS: f64 = 30.0 * 86_400.0;
/// Maximum plausible forward timestamp jump between consecutive events (24 hours).
const MAX_SANE_EVENT_DELTA_SECS: f64 = 86_400.0;

fn sanitize_duration(secs: f64) -> Option<f64> {
    (secs.is_finite() && (0.0..=MAX_SANE_DURATION_SECS).contains(&secs)).then_some(secs)
}

fn sanitize_event_timestamp(raw_ts: f64, current_max_ts: f64) -> Option<f64> {
    if !raw_ts.is_finite() || raw_ts < 0.0 || raw_ts > MAX_SANE_DURATION_SECS {
        return None;
    }
    if raw_ts > current_max_ts && (raw_ts - current_max_ts) > MAX_SANE_EVENT_DELTA_SECS {
        return None;
    }
    Some(raw_ts)
}

fn extract_header_duration(content: &str) -> Option<f64> {
    let header_line = content.lines().find(|line| !line.trim().is_empty())?;
    let val: serde_json::Value = serde_json::from_str(header_line).ok()?;
    val.get("duration")
        .and_then(|v| v.as_f64())
        .and_then(sanitize_duration)
}

/// Probes an asciicast v2 `.cast` file on disk for its precise duration in seconds,
/// combining the optional header `"duration"` with the last valid event timestamp while
/// ignoring `NaN`, negative, or absurd outlier values.
pub fn probe_cast_duration(path: &Path) -> Option<f64> {
    let file = File::open(path).ok()?;
    let mut lines = BufReader::new(file).lines();
    let mut header_duration = 0.0_f64;
    let mut saw_header = false;
    let mut max_ts = 0.0_f64;

    for line in lines.by_ref().map_while(Result::ok) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !saw_header {
            saw_header = true;
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed)
                && let Some(dur) = val
                    .get("duration")
                    .and_then(|v| v.as_f64())
                    .and_then(sanitize_duration)
            {
                header_duration = dur;
            }
            continue;
        }
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed)
            && let Some(raw_ts) = val
                .as_array()
                .and_then(|arr| arr.first())
                .and_then(|v| v.as_f64())
            && let Some(valid_ts) = sanitize_event_timestamp(raw_ts, max_ts)
        {
            max_ts = max_ts.max(valid_ts);
        }
    }

    saw_header.then_some(max_ts.max(header_duration))
}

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
        let header_duration = extract_header_duration(content).unwrap_or(0.0);
        let cols = usize::from(recording.header.width).max(20);
        let rows = usize::from(recording.header.height).max(5);

        let mut frames = Vec::new();
        let mut explicit_or_osc_markers = Vec::new();
        let mut prompt_markers = Vec::new();
        let mut osc = OscTracker::new();
        let mut max_ts = 0.0_f64;

        for ev in recording.events {
            let ts = if let Some(valid_ts) = sanitize_event_timestamp(ev.timestamp, max_ts) {
                if valid_ts > max_ts {
                    max_ts = valid_ts;
                }
                valid_ts
            } else if !ev.timestamp.is_finite() || ev.timestamp < 0.0 {
                0.0
            } else {
                // Absurd forward outlier delta — clamp frame to last valid timestamp
                // so playback order stays coherent without corrupting total duration.
                max_ts
            };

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
        self.duration_secs = max_ts.max(header_duration);
        self.frames = frames;
        self.markers = markers;
        self.loaded = true;
        self.reset_term();
        Ok(())
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn has_frames(&self) -> bool {
        !self.frames.is_empty()
    }

    pub fn duration_secs(&self) -> f64 {
        self.duration_secs
    }

    pub fn current_time_secs(&self) -> f64 {
        self.current_time_secs
    }

    pub fn progress_fraction(&self) -> f32 {
        if !self.loaded {
            return 0.0;
        }
        if self.duration_secs <= 0.0 {
            return if !self.frames.is_empty() && self.next_frame_idx >= self.frames.len() {
                1.0
            } else {
                0.0
            };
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

    #[test]
    fn duration_uses_header_when_longer_than_events() {
        let cast = r#"{"version": 2, "width": 80, "height": 24, "duration": 18.5}
[0.5, "o", "hello\r\n"]
[3.2, "o", "done\r\n"]
"#;
        let mut player = ReplayPlayer::new();
        player.load_cast_str(cast).expect("load ok");
        assert!((player.duration_secs() - 18.5).abs() < 1e-6);
    }

    #[test]
    fn duration_uses_events_when_longer_than_header() {
        let cast = r#"{"version": 2, "width": 80, "height": 24, "duration": 2.0}
[0.5, "o", "step1\r\n"]
[9.75, "o", "step2\r\n"]
"#;
        let mut player = ReplayPlayer::new();
        player.load_cast_str(cast).expect("load ok");
        assert!((player.duration_secs() - 9.75).abs() < 1e-6);
    }

    #[test]
    fn duration_preserves_sub_second_precision() {
        let cast = r#"{"version": 2, "width": 80, "height": 24}
[0.000015, "o", "$ uptime\r\n"]
[0.000042, "o", "up 4 days\r\n"]
[0.42, "o", "[exit 0]\r\n"]
"#;
        let mut player = ReplayPlayer::new();
        player.load_cast_str(cast).expect("load ok");
        assert!((player.duration_secs() - 0.42).abs() < 1e-6);

        let micro_cast = r#"{"version": 2, "width": 80, "height": 24}
[0.000008, "o", "$ uname\r\n"]
[0.000031, "o", "Linux\r\n"]
"#;
        player.load_cast_str(micro_cast).expect("load ok");
        assert!((player.duration_secs() - 0.000031).abs() < 1e-9);
    }

    #[test]
    fn duration_ignores_negative_and_absurd_outlier_timestamps() {
        let cast = r#"{"version": 2, "width": 80, "height": 24, "duration": -5.0}
[-3.5, "o", "bad-neg\r\n"]
[1.2, "o", "valid1\r\n"]
[2.8, "o", "valid2\r\n"]
[1798467784.0, "o", "epoch-outlier\r\n"]
"#;
        let mut player = ReplayPlayer::new();
        player.load_cast_str(cast).expect("load ok");
        assert!((player.duration_secs() - 2.8).abs() < 1e-6);
        assert!(player.has_frames());
    }

    #[test]
    fn probe_cast_duration_matches_player_duration() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("bssh_probe_test_{}.cast", std::process::id()));
        let cast = r#"{"version": 2, "width": 80, "height": 24, "duration": 0.45}
[0.00001, "o", "$ ls\r\n"]
[0.12, "o", "file.txt\r\n"]
[1798467784.0, "o", "outlier\r\n"]
"#;
        fs::write(&path, cast).expect("write temp cast");
        let probed = probe_cast_duration(&path);
        let _ = fs::remove_file(&path);
        assert_eq!(probed, Some(0.45));
    }
}
