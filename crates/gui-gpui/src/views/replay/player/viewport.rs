//! Replay terminal viewport and ANSI span rendering.

use bssh_gui_core::terminal::TerminalGridSnapshot;
use gpui::{AnyElement, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, to_gpui, with_alpha};

pub(super) fn render_replay_viewport(
    ws: &BsshWorkspace,
    selected_idx: usize,
    clean_title: &str,
    progress: f32,
    tokens: &PaletteTokens,
) -> AnyElement {
    let active_replay = &ws.core.replays[selected_idx];
    let mut viewport = div()
        .id("replay-viewport-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .m(px(14.0))
        .p(px(16.0))
        .gap(px(2.0))
        .rounded(px(10.0))
        .bg(tokens.terminal_bg())
        .border_1()
        .border_color(tokens.border_subtle)
        .font_family(FONT_MONO)
        .text_size(px(ws.core.effects.font_size_px))
        .overflow_y_scroll()
        .overflow_x_scroll();

    if ws.core.replay_player.is_loaded() {
        let grid = ws.core.replay_player.snapshot_grid(&ws.core.palette());
        viewport = append_grid_lines(viewport, &grid, tokens);
    } else if active_replay.preview_lines.is_empty() {
        viewport = viewport.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(11.5))
                .text_color(tokens.text_muted)
                .child("Press Play or click a recording to load its asciicast stream."),
        );
    } else {
        let total = active_replay.preview_lines.len();
        let visible = if progress <= 0.01 {
            total
        } else {
            ((total as f32 * progress).ceil() as usize).clamp(1, total)
        };
        viewport = viewport.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .pb(px(4.0))
                .text_size(px(10.5))
                .text_color(tokens.text_muted)
                .child(format!(
                    "# asciicast v2 · {} · {} · {total} preview lines",
                    clean_title, active_replay.recorded_at
                )),
        );
        for line in active_replay.preview_lines.iter().take(visible) {
            let trimmed = line.trim_start();
            let color = if trimmed.starts_with("$ ") || trimmed.starts_with("# ") {
                tokens.accent_sage
            } else if trimmed.starts_with("ERR")
                || trimmed.starts_with("error")
                || trimmed.starts_with("fatal")
                || trimmed.starts_with("[timed out]")
            {
                tokens.status_err
            } else if trimmed.starts_with("[exit 0]") {
                tokens.status_ok
            } else if trimmed.starts_with("[exit ") {
                tokens.ai_amber
            } else {
                tokens.text_secondary
            };
            viewport = viewport.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_color(color)
                    .child(line.clone()),
            );
        }
    }
    viewport.into_any_element()
}

fn append_grid_lines(
    mut viewport: gpui::Stateful<gpui::Div>,
    grid: &TerminalGridSnapshot,
    tokens: &PaletteTokens,
) -> gpui::Stateful<gpui::Div> {
    let last_non_empty = grid
        .lines
        .iter()
        .rposition(|row| row.iter().any(|c| c.ch != ' ' && c.ch != '\0'))
        .map_or(0, |i| i + 1)
        .max(grid.cursor_row.saturating_add(1))
        .min(grid.lines.len());
    if last_non_empty == 0 {
        return viewport.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(11.5))
                .text_color(tokens.text_muted)
                .child("Playback at start — press Play or click the timeline to scrub."),
        );
    }
    for row in grid.lines.iter().take(last_non_empty) {
        let trimmed_len = row
            .iter()
            .rposition(|c| c.ch != ' ' && c.ch != '\0')
            .map_or(0, |i| i + 1);
        if trimmed_len == 0 {
            viewport = viewport.child(
                div()
                    .flex_shrink_0()
                    .h(px(15.0))
                    .whitespace_nowrap()
                    .child(" "),
            );
            continue;
        }
        let mut row_el = div().flex().flex_row().flex_shrink_0().whitespace_nowrap();
        let mut run_text = String::new();
        let mut run_fg = row[0].fg;
        let mut run_bold = row[0].bold;
        let mut run_italic = row[0].italic;
        let mut run_dim = row[0].dim;
        let mut run_underline = row[0].underline;

        for cell in &row[..trimmed_len] {
            if cell.wide_spacer {
                continue;
            }
            let ch = if cell.ch == '\0' { ' ' } else { cell.ch };
            if cell.fg == run_fg
                && cell.bold == run_bold
                && cell.italic == run_italic
                && cell.dim == run_dim
                && cell.underline == run_underline
            {
                run_text.push(ch);
            } else {
                let text = std::mem::take(&mut run_text);
                row_el = row_el.child(render_ansi_span(
                    text,
                    run_fg,
                    run_bold,
                    run_italic,
                    run_dim,
                    run_underline,
                ));
                run_fg = cell.fg;
                run_bold = cell.bold;
                run_italic = cell.italic;
                run_dim = cell.dim;
                run_underline = cell.underline;
                run_text.push(ch);
            }
        }
        if !run_text.is_empty() {
            row_el = row_el.child(render_ansi_span(
                run_text,
                run_fg,
                run_bold,
                run_italic,
                run_dim,
                run_underline,
            ));
        }
        viewport = viewport.child(row_el);
    }
    viewport
}

fn render_ansi_span(
    text: String,
    fg: bssh_gui_core::theme::RgbaColor,
    bold: bool,
    italic: bool,
    dim: bool,
    underline: bool,
) -> gpui::Div {
    let color = if dim {
        with_alpha(to_gpui(fg), 0.62)
    } else {
        to_gpui(fg)
    };
    let mut span = div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .text_color(color)
        .font_weight(if bold {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        });
    if italic {
        span = span.italic();
    }
    if underline {
        span = span.underline();
    }
    span.child(text)
}
