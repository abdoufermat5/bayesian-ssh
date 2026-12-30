use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Terminal width in columns, between 60 and 160; 100 when unknown.
pub fn width() -> usize {
    let cols = crossterm::terminal::size()
        .map(|(c, _)| c as usize)
        .ok()
        .filter(|c| *c > 0)
        .or_else(|| std::env::var("COLUMNS").ok()?.parse().ok())
        .unwrap_or(100);
    cols.clamp(60, 160)
}

/// Display width of `s`, ignoring ANSI color codes.
pub fn display_width(s: &str) -> usize {
    strip_ansi(s).width()
}

pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Cut plain text to `max` columns, ending with `…`.
pub fn truncate(s: &str, max: usize) -> String {
    truncate_for(s, max, true)
}

/// Cut plain text to `max` columns, ending with `…` when `unicode` is true or
/// `...` (clipped to `max`) when ASCII-only.
pub fn truncate_for(s: &str, max: usize, unicode: bool) -> String {
    if max == 0 {
        return String::new();
    }
    if s.width() <= max {
        return s.to_string();
    }
    let (ellipsis, ell_w) = if unicode {
        ("…", 1)
    } else if max >= 3 {
        ("...", 3)
    } else {
        (&"..."[..max], max)
    };
    let budget = max.saturating_sub(ell_w);
    let mut out = String::new();
    let mut w = 0;
    for c in s.chars() {
        let cw = c.width().unwrap_or(0);
        if w + cw > budget {
            break;
        }
        out.push(c);
        w += cw;
    }
    out.push_str(ellipsis);
    out
}

/// Cut possibly ANSI-styled text to `max` display columns, preserving active
/// SGR sequences and resetting at the end when cut.
pub(super) fn truncate_styled(s: &str, max: usize, unicode: bool) -> String {
    if max == 0 {
        return String::new();
    }
    if display_width(s) <= max {
        return s.to_string();
    }

    let (ellipsis, ell_w) = if unicode {
        ("…", 1)
    } else if max >= 3 {
        ("...", 3)
    } else {
        (&"..."[..max], max)
    };
    let budget = max.saturating_sub(ell_w);

    let mut out = String::with_capacity(s.len());
    let mut w = 0;
    let mut saw_ansi = false;
    let mut chars = s.chars().peekable();

    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            saw_ansi = true;
            out.push(c);
            if let Some(bracket) = chars.next() {
                out.push(bracket);
            }
            for seq_c in chars.by_ref() {
                out.push(seq_c);
                if seq_c.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }

        let cw = c.width().unwrap_or(0);
        if w + cw > budget {
            break;
        }
        out.push(c);
        w += cw;
    }

    out.push_str(ellipsis);
    if saw_ansi {
        out.push_str("\x1b[0m");
    }
    out
}

/// Pad (possibly colored) text with trailing spaces to `w` columns.
pub fn pad(s: &str, w: usize) -> String {
    let n = display_width(s);
    if n >= w {
        s.to_string()
    } else {
        format!("{s}{}", " ".repeat(w - n))
    }
}

/// Pad (possibly colored) text with leading spaces to `w` columns.
pub(super) fn pad_left(s: &str, w: usize) -> String {
    let n = display_width(s);
    if n >= w {
        s.to_string()
    } else {
        format!("{}{s}", " ".repeat(w - n))
    }
}

/// Wrap plain text at spaces to `width` columns. Lines after the first start
/// with `indent` spaces; a word longer than a line is cut.
pub fn wrap(s: &str, width: usize, indent: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut avail = width.max(4);
    for word in s.split(' ') {
        let ww = word.width();
        let lw = line.width();
        if lw > 0 && lw + 1 + ww > avail {
            lines.push(std::mem::take(&mut line));
            avail = width.saturating_sub(indent).max(4);
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    let pad = " ".repeat(indent);
    lines
        .into_iter()
        .enumerate()
        .map(|(i, l)| if i == 0 { l } else { format!("{pad}{l}") })
        .collect()
}
