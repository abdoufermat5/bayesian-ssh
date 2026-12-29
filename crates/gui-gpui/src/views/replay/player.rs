//! Asciicast recordings list and replay viewport rendering.

use bssh_gui_core::terminal::TerminalGridSnapshot;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::controls::render_replay_controls;
use super::{
    ReplayFilter, active_replay_filter, format_entry_duration, format_replay_title,
    record_loaded_duration, render_empty_replays, replay_kind_badge, resolve_entry_duration_secs,
    set_replay_filter,
};
use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, primary_cta_button, sculpted_card, section_eyebrow, status_dot,
};
use crate::components::resize_handle::{ResizeTarget, col_resize_handle};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, to_gpui, with_alpha};

pub(super) fn render_recordings_tab(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let replays = &ws.core.replays;
    if replays.is_empty() {
        return render_empty_replays(tokens);
    }

    let selected_idx = ws
        .selected_replay_index
        .min(replays.len().saturating_sub(1));
    let active_replay = &replays[selected_idx];
    let (active_is_ai, active_title) = format_replay_title(&active_replay.host);
    let player = &ws.core.replay_player;
    let player_loaded = player.is_loaded();

    if player_loaded && player.duration_secs() > 0.0 {
        record_loaded_duration(active_replay.id, player.duration_secs());
    }

    let progress = if player_loaded {
        player.progress_fraction().clamp(0.0, 1.0)
    } else {
        ws.replay_progress.clamp(0.0, 1.0)
    };
    let duration_secs = if player_loaded && player.duration_secs() > 0.0 {
        player.duration_secs()
    } else {
        resolve_entry_duration_secs(active_replay)
    };
    let current_time_secs = if player_loaded {
        player.current_time_secs().max(0.0)
    } else {
        (duration_secs * f64::from(progress)).max(0.0)
    };

    let total_count = replays.len();
    let ai_count = replays
        .iter()
        .filter(|entry| format_replay_title(&entry.host).0)
        .count();
    let ssh_count = total_count.saturating_sub(ai_count);
    let filter = active_replay_filter();

    div()
        .flex()
        .flex_row()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(
            sculpted_card(tokens)
                .flex()
                .flex_col()
                .w(px(ws.clamp_panel_width(
                    ws.splits.replay_list_width,
                    220.0,
                    400.0,
                )))
                .flex_shrink_0()
                .min_h_0()
                .overflow_hidden()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px(px(14.0))
                        .py(px(10.0))
                        .border_b_1()
                        .border_color(tokens.border_subtle)
                        .child(section_eyebrow("RECORDINGS", tokens))
                        .child(pill_chip(
                            format!("{total_count}"),
                            tokens.text_secondary,
                            tokens,
                        )),
                )
                .child(render_filter_bar(
                    filter,
                    total_count,
                    ssh_count,
                    ai_count,
                    tokens,
                    cx,
                ))
                .child(render_recording_list(ws, selected_idx, filter, tokens, cx)),
        )
        .child(col_resize_handle(
            "replay-list-col-resize",
            ResizeTarget::ReplayListCol,
            ws,
            tokens,
            cx,
        ))
        .child(
            sculpted_card(tokens)
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px(px(16.0))
                        .py(px(12.0))
                        .gap(px(10.0))
                        .border_b_1()
                        .border_color(tokens.border_subtle)
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .flex_1()
                                .min_w_0()
                                .child(replay_kind_badge(active_is_ai, tokens))
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_primary)
                                        .truncate()
                                        .child(active_title.clone()),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(10.5))
                                        .text_color(tokens.text_muted)
                                        .whitespace_nowrap()
                                        .flex_shrink_0()
                                        .child(format!("· {}", active_replay.recorded_at)),
                                )
                                .child(if active_replay.pqc_signed {
                                    pill_chip("PQC Signed", tokens.status_ok, tokens)
                                } else {
                                    pill_chip("Local Cast", tokens.text_secondary, tokens)
                                }),
                        )
                        .child(
                            primary_cta_button("replay-export-md", "Export Runbook (.md)", tokens)
                                .flex_shrink_0()
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
                                    match this.core.export_replay_runbook(selected_idx) {
                                        Ok((path, runbook)) => this.push_toast(format!(
                                            "Saved {} ({} snippets, {} redacted)",
                                            path.display(),
                                            runbook.snippets.len(),
                                            runbook.redactions_applied
                                        )),
                                        Err(err) => {
                                            this.push_toast(format!("Runbook export failed: {err}"))
                                        }
                                    }
                                    cx.notify();
                                })),
                        ),
                )
                .child(render_replay_viewport(
                    ws,
                    selected_idx,
                    &active_title,
                    progress,
                    tokens,
                ))
                .child(render_replay_controls(
                    ws,
                    selected_idx,
                    progress,
                    current_time_secs,
                    duration_secs,
                    tokens,
                    cx,
                )),
        )
        .into_any_element()
}

fn render_filter_bar(
    active: ReplayFilter,
    all_count: usize,
    ssh_count: usize,
    ai_count: usize,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let hover_wash = tokens.hover_wash();
    let pills = [
        (ReplayFilter::All, "All", all_count, tokens.text_primary),
        (ReplayFilter::Ssh, "SSH", ssh_count, tokens.accent_sage),
        (ReplayFilter::Ai, "AI", ai_count, tokens.ai_amber),
    ];

    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .px(px(10.0))
        .py(px(8.0))
        .border_b_1()
        .border_color(tokens.border_subtle)
        .flex_shrink_0();

    for (idx, (kind, label, count, accent)) in pills.into_iter().enumerate() {
        let is_active = active == kind;
        let bg = if is_active {
            tokens.tint(accent, 0.14)
        } else {
            tokens.tint(tokens.bg_base, 0.45)
        };
        let border = if is_active {
            tokens.tint(accent, 0.42)
        } else {
            tokens.border_subtle
        };
        let fg = if is_active {
            accent
        } else {
            tokens.text_secondary
        };

        row = row.child(
            div()
                .id(("replay-filter-pill", idx))
                .flex()
                .flex_row()
                .items_center()
                .justify_center()
                .flex_1()
                .gap(px(5.0))
                .h(px(26.0))
                .px(px(8.0))
                .rounded(px(6.5))
                .bg(bg)
                .border_1()
                .border_color(border)
                .cursor_pointer()
                .whitespace_nowrap()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    set_replay_filter(kind);
                    let current_matches = this
                        .core
                        .replays
                        .get(this.selected_replay_index)
                        .is_some_and(|entry| {
                            matches_filter(format_replay_title(&entry.host).0, kind)
                        });
                    if !current_matches
                        && let Some((first_idx, entry)) =
                            this.core.replays.iter().enumerate().find(|(_, entry)| {
                                matches_filter(format_replay_title(&entry.host).0, kind)
                            })
                    {
                        let entry_id = entry.id;
                        this.selected_replay_index = first_idx;
                        this.replay_progress = 0.0;
                        this.replay_playing = false;
                        if this.core.load_replay_into_player(first_idx).is_ok() {
                            this.core.replay_player.set_speed(this.replay_speed);
                            record_loaded_duration(
                                entry_id,
                                this.core.replay_player.duration_secs(),
                            );
                        }
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(if is_active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(fg)
                        .child(label),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(if is_active { accent } else { tokens.text_muted })
                        .child(format!("{count}")),
                ),
        );
    }

    row.into_any_element()
}

fn matches_filter(is_ai: bool, filter: ReplayFilter) -> bool {
    match filter {
        ReplayFilter::All => true,
        ReplayFilter::Ssh => !is_ai,
        ReplayFilter::Ai => is_ai,
    }
}

fn render_recording_list(
    ws: &BsshWorkspace,
    selected_idx: usize,
    filter: ReplayFilter,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mut list = div()
        .id("replay-list-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(10.0))
        .gap(px(6.0))
        .overflow_y_scroll();

    let mut shown = 0usize;
    for (idx, entry) in ws.core.replays.iter().enumerate() {
        let (is_ai, display_title) = format_replay_title(&entry.host);
        if !matches_filter(is_ai, filter) {
            continue;
        }
        shown += 1;

        let is_selected = idx == selected_idx;
        let hover_wash = tokens.hover_wash();
        let entry_id = entry.id;
        let duration_label = format_entry_duration(entry);

        list = list.child(
            div()
                .id(("replay-row", idx))
                .flex()
                .flex_col()
                .p(px(10.0))
                .gap(px(5.0))
                .rounded(px(9.0))
                .flex_shrink_0()
                .bg(if is_selected {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.bg_base, 0.48)
                })
                .border_1()
                .border_color(if is_selected {
                    if is_ai {
                        tokens.ai_amber
                    } else {
                        tokens.accent_sage
                    }
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.selected_replay_index = idx;
                    this.replay_progress = 0.0;
                    this.replay_playing = false;
                    if let Err(err) = this.core.load_replay_into_player(idx) {
                        this.push_toast(format!("Unable to load recording: {err}"));
                    } else {
                        this.core.replay_player.set_speed(this.replay_speed);
                        record_loaded_duration(entry_id, this.core.replay_player.duration_secs());
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .flex_1()
                                .min_w_0()
                                .child(replay_kind_badge(is_ai, tokens))
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_primary)
                                        .truncate()
                                        .child(display_title),
                                ),
                        )
                        .child(status_dot(
                            if entry.pqc_signed {
                                tokens.status_ok
                            } else {
                                tokens.text_muted
                            },
                            5.0,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.0))
                                .text_color(tokens.text_muted)
                                .truncate()
                                .child(entry.recorded_at.clone()),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tokens.text_secondary)
                                .whitespace_nowrap()
                                .flex_shrink_0()
                                .child(duration_label),
                        ),
                ),
        );
    }

    if shown == 0 {
        let empty_msg = match filter {
            ReplayFilter::Ssh => "No SSH session recordings yet",
            ReplayFilter::Ai => "No AI command recordings yet",
            ReplayFilter::All => "No recordings available",
        };
        list = list.child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .py(px(28.0))
                .px(px(12.0))
                .gap(px(10.0))
                .child(icon("terminal", 18.0, tokens.text_muted))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_secondary)
                        .child(empty_msg),
                )
                .child(
                    ghost_button(
                        "replay-filter-reset",
                        "Show All",
                        tokens.accent_sage,
                        tokens,
                    )
                    .on_click(cx.listener(|_this, _ev, _window, cx| {
                        set_replay_filter(ReplayFilter::All);
                        cx.notify();
                    })),
                ),
        );
    }

    list.into_any_element()
}

fn render_replay_viewport(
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
