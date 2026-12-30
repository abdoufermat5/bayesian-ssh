//! Shared CLI UI primitives for all `bssh` commands.
//!
//! Color carries meaning only (status, risk, emphasis), always paired with text
//! or a glyph. Colors use the 16 ANSI slots so they follow the user's terminal
//! theme. Output for pipes, `NO_COLOR`, and tests degrades cleanly to plain
//! text; non-UTF-8 locales fall back to ASCII glyphs and rules.

use chrono::{DateTime, Local, Utc};
use std::io::IsTerminal;

mod prompts;
mod tables;

pub use prompts::{display_width, pad, strip_ansi, truncate, truncate_for, width, wrap};
pub use tables::{KvList, Table};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    /// Metadata: labels, ids, times.
    Dim,
    /// Titles and the program of a command.
    Strong,
    /// Allowed, done, nothing risky.
    Ok,
    /// Waiting for a person, privilege, service changes.
    Warn,
    /// Denied, destructive, failed.
    Bad,
    /// Running, network.
    Info,
    /// The agent's own words.
    Quote,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Ok,
    Ask,
    Bad,
    Running,
    Waiting,
    Idle,
    Undo,
    /// Left rail of a block of commands or output.
    Rail,
    Arrow,
    Ellipsis,
    /// Separator between facts on one line.
    Dot,
}

/// How to draw: with or without color, with Unicode glyphs or ASCII.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Style {
    pub color: bool,
    pub unicode: bool,
}

impl Style {
    /// For stdout: color on a terminal unless `NO_COLOR` is set, Unicode
    /// unless the locale says otherwise.
    pub fn terminal() -> Self {
        let color = std::io::stdout().is_terminal() && no_color_unset();
        Style {
            color,
            unicode: locale_is_utf8(),
        }
    }

    /// For stderr: color on a terminal unless `NO_COLOR` is set, Unicode
    /// unless the locale says otherwise.
    pub fn stderr() -> Self {
        let color = std::io::stderr().is_terminal() && no_color_unset();
        Style {
            color,
            unicode: locale_is_utf8(),
        }
    }

    /// No color, Unicode glyphs: the MCP text content and tests.
    pub fn plain() -> Self {
        Style {
            color: false,
            unicode: true,
        }
    }

    pub fn paint(&self, tone: Tone, s: &str) -> String {
        if !self.color || s.is_empty() {
            return s.to_string();
        }
        let sgr = match tone {
            Tone::Plain => return s.to_string(),
            Tone::Dim => "90",
            Tone::Strong => "1",
            Tone::Ok => "32",
            Tone::Warn => "33",
            Tone::Bad => "31",
            Tone::Info => "34",
            Tone::Quote => "3",
        };
        format!("\x1b[{sgr}m{s}\x1b[0m")
    }

    pub fn glyph(&self, g: Glyph) -> &'static str {
        match (g, self.unicode) {
            (Glyph::Ok, true) => "✓",
            (Glyph::Ok, false) => "+",
            (Glyph::Ask, true) => "◆",
            (Glyph::Ask, false) => "?",
            (Glyph::Bad, true) => "✗",
            (Glyph::Bad, false) => "x",
            (Glyph::Running, true) => "●",
            (Glyph::Running, false) => "*",
            (Glyph::Waiting, true) => "◌",
            (Glyph::Waiting, false) => "~",
            (Glyph::Idle, true) => "○",
            (Glyph::Idle, false) => "o",
            (Glyph::Undo, true) => "↺",
            (Glyph::Undo, false) => "<",
            (Glyph::Rail, true) => "│",
            (Glyph::Rail, false) => "|",
            (Glyph::Arrow, true) => "→",
            (Glyph::Arrow, false) => "->",
            (Glyph::Ellipsis, true) => "…",
            (Glyph::Ellipsis, false) => "...",
            (Glyph::Dot, true) => "·",
            (Glyph::Dot, false) => "-",
        }
    }

    /// A glyph in its tone: `✓` green, `◆` amber, `✗` red.
    pub fn mark(&self, g: Glyph) -> String {
        let tone = match g {
            Glyph::Ok => Tone::Ok,
            Glyph::Ask | Glyph::Waiting => Tone::Warn,
            Glyph::Bad => Tone::Bad,
            Glyph::Running | Glyph::Undo => Tone::Info,
            _ => Tone::Dim,
        };
        self.paint(tone, self.glyph(g))
    }

    /// A section label: `WHAT THIS DOES`, dim.
    pub fn label(&self, s: &str) -> String {
        self.paint(Tone::Dim, &s.to_uppercase())
    }

    /// Cut plain text to `max` columns, matching this style's Unicode/ASCII setting.
    pub fn truncate(&self, s: &str, max: usize) -> String {
        truncate_for(s, max, self.unicode)
    }

    /// `a · b · c` with dim separators, skipping empty parts.
    pub fn facts(&self, parts: &[&str]) -> String {
        let sep = format!(" {} ", self.paint(Tone::Dim, self.glyph(Glyph::Dot)));
        parts
            .iter()
            .filter(|p| !p.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(&sep)
    }
}

fn no_color_unset() -> bool {
    std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty())
}

fn locale_is_utf8() -> bool {
    for var in ["LC_ALL", "LC_CTYPE", "LANG"] {
        if let Ok(v) = std::env::var(var)
            && !v.is_empty()
        {
            let v = v.to_ascii_lowercase();
            return v.contains("utf-8") || v.contains("utf8");
        }
    }
    // No locale at all: modern terminals are UTF-8.
    true
}

// ------------------------------------------------------------ layout primitives

/// Render a clean bold heading with optional dimmed metadata (`title  meta`).
pub fn heading(style: &Style, title: &str, meta: Option<&str>) -> String {
    let main = style.paint(Tone::Strong, title);
    match meta {
        Some(m) if !m.is_empty() => format!("{main}  {}", style.paint(Tone::Dim, m)),
        _ => main,
    }
}

/// The 8-character form of an id, used everywhere but `--json`.
/// `change-696de2f2` becomes `696de2f2`.
pub fn short_id(id: &str) -> String {
    let id = id.strip_prefix("change-").unwrap_or(id);
    id.chars().take(8).collect()
}

// ----------------------------------------------------------------- time

fn parse(ts: &str) -> Option<DateTime<Local>> {
    DateTime::parse_from_rfc3339(ts)
        .ok()
        .map(|t| t.with_timezone(&Local))
}

/// Local clock time, `17:24:31`. Unparseable input comes back as it is.
pub fn clock(ts: &str) -> String {
    parse(ts)
        .map(|t| t.format("%H:%M:%S").to_string())
        .unwrap_or_else(|| ts.to_string())
}

/// Local clock time without seconds, `17:24`. Unparseable input comes back as it is.
pub fn clock_hm(ts: &str) -> String {
    parse(ts)
        .map(|t| t.format("%H:%M").to_string())
        .unwrap_or_else(|| ts.to_string())
}

/// `today 17:23`, `yesterday 09:10`, `Oct 22 17:23`, `2025-12-01 08:00`.
pub fn day_clock(ts: &str, now: DateTime<Utc>) -> String {
    let Some(t) = parse(ts) else {
        return ts.to_string();
    };
    let today = now.with_timezone(&Local).date_naive();
    let day = t.date_naive();
    let hm = t.format("%H:%M");
    if day == today {
        format!("today {hm}")
    } else if today.pred_opt() == Some(day) {
        format!("yesterday {hm}")
    } else if t.format("%Y").to_string() == now.with_timezone(&Local).format("%Y").to_string() {
        format!("{} {hm}", t.format("%b %-d"))
    } else {
        format!("{} {hm}", t.format("%Y-%m-%d"))
    }
}

/// Time left as `4:41`, or `1 h 05` past an hour; `expired` once past.
pub fn expires_in(ts: &str, now: DateTime<Utc>) -> String {
    let Ok(t) = DateTime::parse_from_rfc3339(ts) else {
        return ts.to_string();
    };
    let secs = (t.with_timezone(&Utc) - now).num_seconds();
    if secs <= 0 {
        return "expired".into();
    }
    if secs >= 3600 {
        format!("{} h {:02}", secs / 3600, (secs % 3600) / 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}

/// `just now`, `40 s ago`, `2 min ago`, `3 h ago`, `5 days ago`.
pub fn ago(ts: &str, now: DateTime<Utc>) -> String {
    let Ok(t) = DateTime::parse_from_rfc3339(ts) else {
        return ts.to_string();
    };
    let secs = (now - t.with_timezone(&Utc)).num_seconds().max(0);
    match secs {
        0..=4 => "just now".into(),
        5..=59 => format!("{secs} s ago"),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86_399 => format!("{} h ago", secs / 3600),
        _ => format!("{} days ago", secs / 86_400),
    }
}

/// `0.2 s`, `12 s`, `1 min 50 s`, `2 h 05 min`.
pub fn duration_ms(ms: u64) -> String {
    let secs = ms / 1000;
    if ms < 10_000 {
        format!("{:.1} s", ms as f64 / 1000.0)
    } else if secs < 60 {
        format!("{secs} s")
    } else if secs < 3600 {
        format!("{} min {} s", secs / 60, secs % 60)
    } else {
        format!("{} h {:02} min", secs / 3600, (secs % 3600) / 60)
    }
}

// ---------------------------------------------------------------- width

#[cfg(test)]
mod tests;
