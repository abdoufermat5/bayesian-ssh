use super::prompts::{pad_left, truncate_styled};
use super::{Style, Tone, display_width, pad, width};
use std::collections::HashSet;

/// ANSI-aware, terminal-width-responsive table.
#[derive(Debug, Clone)]
pub struct Table {
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    right_aligned: HashSet<usize>,
}

impl Table {
    pub fn new(headers: &[&str]) -> Self {
        Self {
            headers: headers.iter().map(|h| (*h).to_string()).collect(),
            rows: Vec::new(),
            right_aligned: HashSet::new(),
        }
    }

    pub fn align_right(mut self, col: usize) -> Self {
        self.right_aligned.insert(col);
        self
    }

    pub fn row(&mut self, cells: Vec<String>) {
        self.rows.push(cells);
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn render(&self, style: &Style) -> String {
        self.render_with_width(style, width())
    }

    pub(super) fn render_with_width(&self, style: &Style, max_width: usize) -> String {
        const GAP: usize = 2;

        let ncols = self.headers.len();
        if ncols == 0 {
            return String::new();
        }

        let upper_headers: Vec<String> = self.headers.iter().map(|h| h.to_uppercase()).collect();
        let mut widths: Vec<usize> = upper_headers.iter().map(|h| display_width(h)).collect();

        for row in &self.rows {
            for (i, cell) in row.iter().enumerate().take(ncols) {
                widths[i] = widths[i].max(display_width(cell));
            }
        }

        let gap_total = GAP * ncols.saturating_sub(1);
        let mut total: usize = widths.iter().sum::<usize>() + gap_total;
        while total > max_width {
            // Shrink the widest flexible column first (> 4 cols), falling back to > 1.
            let candidate = widths
                .iter()
                .enumerate()
                .filter(|(_, w)| **w > 4)
                .max_by_key(|(_, w)| **w)
                .or_else(|| {
                    widths
                        .iter()
                        .enumerate()
                        .filter(|(_, w)| **w > 1)
                        .max_by_key(|(_, w)| **w)
                });
            let Some((idx, _)) = candidate else {
                break;
            };
            widths[idx] -= 1;
            total -= 1;
        }

        let mut lines = Vec::with_capacity(self.rows.len() + 2);

        // Header line
        let header_cells: Vec<String> = (0..ncols)
            .map(|i| {
                let fitted = truncate_styled(&upper_headers[i], widths[i], style.unicode);
                let styled = style.paint(Tone::Dim, &fitted);
                align_cell(
                    &styled,
                    widths[i],
                    self.right_aligned.contains(&i),
                    i + 1 == ncols,
                )
            })
            .collect();
        lines.push(header_cells.join("  "));

        // Horizontal rule matched to actual table width
        let table_width: usize = widths.iter().sum::<usize>() + gap_total;
        let rule_char = if style.unicode { "─" } else { "-" };
        lines.push(style.paint(Tone::Dim, &rule_char.repeat(table_width)));

        // Data rows
        for row in &self.rows {
            let cells: Vec<String> = (0..ncols)
                .map(|i| {
                    let raw = row.get(i).map(String::as_str).unwrap_or("");
                    let fitted = truncate_styled(raw, widths[i], style.unicode);
                    align_cell(
                        &fitted,
                        widths[i],
                        self.right_aligned.contains(&i),
                        i + 1 == ncols,
                    )
                })
                .collect();
            lines.push(cells.join("  "));
        }

        lines.join("\n")
    }
}

fn align_cell(s: &str, width: usize, right: bool, is_last: bool) -> String {
    if right {
        pad_left(s, width)
    } else if is_last {
        s.to_string()
    } else {
        pad(s, width)
    }
}

/// Uniformly aligned key-value list with dim labels.
#[derive(Debug, Clone, Default)]
pub struct KvList {
    items: Vec<(String, String)>,
}

impl KvList {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.items.push((key.into(), value.into()));
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn render(&self, style: &Style) -> String {
        if self.items.is_empty() {
            return String::new();
        }
        let key_width = self
            .items
            .iter()
            .map(|(k, _)| display_width(k))
            .max()
            .unwrap_or(0);
        self.items
            .iter()
            .map(|(k, v)| {
                let label = pad(&style.paint(Tone::Dim, k), key_width);
                format!("  {label}  {v}")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

// ------------------------------------------------------------------ ids
