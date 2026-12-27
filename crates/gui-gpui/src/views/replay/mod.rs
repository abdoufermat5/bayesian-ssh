//! Signed Asciicast Replay Player, Connection History & Runbook Exporter (`WorkspaceMode::Replay`).

mod controls;
mod history_panel;

use self::controls::render_replay_controls;
use bssh_gui_core::terminal::TerminalGridSnapshot;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    pill_chip, primary_cta_button, sculpted_card, section_eyebrow, status_dot,
};
use crate::components::resize_handle::{ResizeTarget, col_resize_handle};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, to_gpui};

const SCRUB_SEGMENTS: usize = 40;
const SPEED_OPTIONS: [(&str, f32); 4] = [("0.5x", 0.5), ("1x", 1.0), ("2x", 2.0), ("4x", 4.0)];

/// Renders the Replay & Connection History workspace.
pub fn render_replay(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_tab = ws.replay_tab.min(1);
    let tab_bar = render_replay_tab_bar(
        active_tab,
        ws.core.replays.len(),
        ws.core.session_history.len(),
        tokens,
        cx,
    );
    let body = if active_tab == 1 {
        history_panel::render_history_panel(ws, tokens, cx)
    } else {
        render_recordings_tab(ws, tokens, cx)
    };

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(16.0))
        .py(px(8.0))
        .gap(px(10.0))
        .child(tab_bar)
        .child(body)
        .into_any_element()
}

fn render_replay_tab_bar(
    active_tab: usize,
    replay_count: usize,
    history_count: usize,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let hover_wash = tokens.hover_wash();
    let tabs = [
        (0usize, "play", "Asciicast Recordings", replay_count),
        (1usize, "terminal", "Connection History", history_count),
    ];

    let mut bar = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .p(px(4.0))
        .rounded(px(10.0))
        .bg(tokens.bg_surface)
        .border_1()
        .border_color(tokens.border_subtle)
        .flex_shrink_0();

    for (idx, icon_name, label, count) in tabs {
        let is_active = active_tab == idx;
        bar = bar.child(
            div()
                .id(("replay-tab", idx))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .h(px(30.0))
                .px(px(12.0))
                .rounded(px(7.0))
                .bg(if is_active {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.text_primary, 0.0)
                })
                .border_1()
                .border_color(if is_active {
                    tokens.border_strong
                } else {
                    tokens.tint(tokens.border_subtle, 0.0)
                })
                .text_size(px(12.0))
                .font_weight(if is_active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if is_active {
                    tokens.text_primary
                } else {
                    tokens.text_secondary
                })
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.replay_tab = idx;
                    this.history_search_focused = false;
                    cx.notify();
                }))
                .child(icon(
                    icon_name,
                    12.5,
                    if is_active {
                        tokens.accent_sage
                    } else {
                        tokens.text_muted
                    },
                ))
                .child(label)
                .child(pill_chip(format!("{count}"), tokens.text_muted, tokens)),
        );
    }

    bar.into_any_element()
}

fn render_recordings_tab(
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
    let player = &ws.core.replay_player;
    let player_loaded = player.is_loaded();
    let progress = if player_loaded {
        player.progress_fraction().clamp(0.0, 1.0)
    } else {
        ws.replay_progress.clamp(0.0, 1.0)
    };
    let duration_secs = if player_loaded && player.duration_secs() > 0.0 {
        player.duration_secs()
    } else {
        active_replay.duration_secs as f64
    };
    let current_sec = if player_loaded {
        player.current_time_secs().max(0.0).round() as u64
    } else {
        (duration_secs * f64::from(progress)).round() as u64
    };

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
                    210.0,
                    380.0,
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
                            format!("{}", replays.len()),
                            tokens.text_secondary,
                            tokens,
                        )),
                )
                .child(render_recording_list(ws, selected_idx, tokens, cx)),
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
                        .gap(px(8.0))
                        .border_b_1()
                        .border_color(tokens.border_subtle)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .min_w_0()
                                .child(icon("play", 14.0, tokens.accent_sage))
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_primary)
                                        .truncate()
                                        .child(format!(
                                            "{} · {}",
                                            active_replay.host, active_replay.recorded_at
                                        )),
                                )
                                .child(if active_replay.pqc_signed {
                                    pill_chip("PQC Signed", tokens.status_ok, tokens)
                                } else {
                                    pill_chip("Local Cast", tokens.text_secondary, tokens)
                                }),
                        )
                        .child(
                            primary_cta_button("replay-export-md", "Export Runbook (.md)", tokens)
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
                .child(render_replay_viewport(ws, selected_idx, progress, tokens))
                .child(render_replay_controls(
                    ws,
                    selected_idx,
                    progress,
                    current_sec,
                    duration_secs,
                    tokens,
                    cx,
                )),
        )
        .into_any_element()
}

fn render_recording_list(
    ws: &BsshWorkspace,
    selected_idx: usize,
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

    for (idx, entry) in ws.core.replays.iter().enumerate() {
        let is_selected = idx == selected_idx;
        let hover_wash = tokens.hover_wash();
        list = list.child(
            div()
                .id(("replay-row", idx))
                .flex()
                .flex_col()
                .p(px(10.0))
                .gap(px(4.0))
                .rounded(px(9.0))
                .bg(if is_selected {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.bg_base, 0.48)
                })
                .border_1()
                .border_color(if is_selected {
                    tokens.accent_sage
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
                                .items_center()
                                .gap(px(6.0))
                                .min_w_0()
                                .child(icon(
                                    "play",
                                    11.5,
                                    if is_selected {
                                        tokens.accent_sage
                                    } else {
                                        tokens.text_muted
                                    },
                                ))
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_primary)
                                        .truncate()
                                        .child(entry.host.clone()),
                                ),
                        )
                        .child(status_dot(
                            if entry.pqc_signed {
                                tokens.status_ok
                            } else {
                                tokens.text_muted
                            },
                            5.5,
                        )),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(tokens.text_muted)
                        .child(format!(
                            "{} · {}",
                            entry.recorded_at,
                            format_duration(entry.duration_secs)
                        )),
                ),
        );
    }
    list.into_any_element()
}

fn render_replay_viewport(
    ws: &BsshWorkspace,
    selected_idx: usize,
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
        .m(px(14.0))
        .p(px(14.0))
        .gap(px(2.0))
        .rounded(px(10.0))
        .bg(tokens.bg_base)
        .border_1()
        .border_color(tokens.border_subtle)
        .font_family(FONT_MONO)
        .text_size(px(ws.core.effects.font_size_px))
        .overflow_y_scroll();

    if ws.core.replay_player.is_loaded() {
        let grid = ws.core.replay_player.snapshot_grid(&ws.core.palette());
        viewport = append_grid_lines(viewport, &grid, tokens);
    } else if active_replay.preview_lines.is_empty() {
        viewport = viewport.child(
            div()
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
                .text_size(px(10.5))
                .text_color(tokens.text_muted)
                .child(format!(
                    "# asciicast v2 · host={} · recorded={} · {total} preview lines",
                    active_replay.host, active_replay.recorded_at
                )),
        );
        for line in active_replay.preview_lines.iter().take(visible) {
            let trimmed = line.trim_start();
            let color = if trimmed.starts_with("$ ") || trimmed.starts_with("# ") {
                tokens.accent_sage
            } else if trimmed.starts_with("ERR")
                || trimmed.starts_with("error")
                || trimmed.starts_with("fatal")
            {
                tokens.status_err
            } else {
                tokens.text_secondary
            };
            viewport = viewport.child(div().text_color(color).child(line.clone()));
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
                .text_size(px(11.5))
                .text_color(tokens.text_muted)
                .child("Playback at 00:00 — press Play or scrub the timeline."),
        );
    }
    for row in grid.lines.iter().take(last_non_empty) {
        let trimmed_len = row
            .iter()
            .rposition(|c| c.ch != ' ' && c.ch != '\0')
            .map_or(0, |i| i + 1);
        if trimmed_len == 0 {
            viewport = viewport.child(div().h(px(14.0)).child(" "));
            continue;
        }
        let mut row_el = div().flex().flex_row().whitespace_nowrap();
        let mut run_text = String::new();
        let mut run_fg = row[0].fg;
        let mut run_bold = row[0].bold;
        for cell in &row[..trimmed_len] {
            let ch = if cell.ch == '\0' { ' ' } else { cell.ch };
            if cell.fg == run_fg && cell.bold == run_bold {
                run_text.push(ch);
            } else {
                let text = std::mem::take(&mut run_text);
                row_el = row_el.child(
                    div()
                        .text_color(to_gpui(run_fg))
                        .font_weight(if run_bold {
                            FontWeight::BOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .child(text),
                );
                run_fg = cell.fg;
                run_bold = cell.bold;
                run_text.push(ch);
            }
        }
        if !run_text.is_empty() {
            row_el = row_el.child(
                div()
                    .text_color(to_gpui(run_fg))
                    .font_weight(if run_bold {
                        FontWeight::BOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .child(run_text),
            );
        }
        viewport = viewport.child(row_el);
    }
    viewport
}

fn render_empty_replays(tokens: &PaletteTokens) -> AnyElement {
    sculpted_card(tokens)
        .flex().flex_col().flex_1().min_h_0().items_center().justify_center().p(px(32.0)).gap(px(14.0))
        .child(
            div().flex().items_center().justify_center().w(px(48.0)).h(px(48.0)).rounded(px(14.0))
                .bg(tokens.tint(tokens.accent_sage, 0.12)).border_1().border_color(tokens.tint(tokens.accent_sage, 0.30))
                .child(icon("play", 22.0, tokens.accent_sage)),
        )
        .child(
            div().flex().flex_col().items_center().gap(px(5.0))
                .child(div().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).text_color(tokens.text_primary).child("No session recordings yet"))
                .child(div().max_w(px(480.0)).text_size(px(12.0)).text_color(tokens.text_secondary).child("Record any SSH session into a local asciicast v2 file to replay terminal output and export redacted Markdown runbooks.")),
        )
        .child(
            div().flex().flex_row().items_center().gap(px(8.0)).px(px(14.0)).py(px(9.0)).rounded(px(9.0))
                .bg(tokens.bg_base).border_1().border_color(tokens.border_subtle)
                .child(icon("terminal", 13.0, tokens.accent_sage))
                .child(div().font_family(FONT_MONO).text_size(px(11.5)).text_color(tokens.text_primary).child("bssh connect <host> --record")),
        )
        .into_any_element()
}

fn truncate_label(text: &str, max_chars: usize) -> String {
    if text.chars().count() > max_chars {
        let prefix: String = text.chars().take(max_chars.saturating_sub(3)).collect();
        format!("{prefix}...")
    } else {
        text.to_string()
    }
}

fn format_duration(secs: u64) -> String {
    format!("{:02}:{:02}", secs / 60, secs % 60)
}
