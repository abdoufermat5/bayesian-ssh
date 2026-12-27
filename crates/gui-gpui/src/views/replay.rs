//! Signed Asciicast Replay & Runbook Exporter (`WorkspaceMode::Replay`).
//!
//! Displays ONLY real recordings loaded from SQLite and local `.cast` files (`ws.core.replays`),
//! renders real `preview_lines`, and exports Markdown runbooks via `core.export_replay_runbook`.

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px, relative};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, primary_cta_button, sculpted_card, section_eyebrow, status_dot,
};
use crate::components::resize_handle::{ResizeTarget, col_resize_handle};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

/// Renders the signed asciicast replay player and runbook export stage.
pub fn render_replay(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let replays = &ws.core.replays;

    if replays.is_empty() {
        return div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(16.0))
            .py(px(8.0))
            .child(render_empty_replays(tokens))
            .into_any_element();
    }

    let selected_idx = ws
        .selected_replay_index
        .min(replays.len().saturating_sub(1));
    let active_replay = &replays[selected_idx];
    let progress = ws.replay_progress.clamp(0.0, 1.0);
    let playing = ws.replay_playing;

    let mut list = div()
        .id("replay-list-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(10.0))
        .gap(px(6.0))
        .overflow_y_scroll();

    for (idx, entry) in replays.iter().enumerate() {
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

    let duration_secs = active_replay.duration_secs;
    let current_sec = (duration_secs as f32 * progress).round() as u64;
    let total_lines = active_replay.preview_lines.len();
    let visible_count = if total_lines == 0 {
        0
    } else if progress <= 0.01 {
        total_lines
    } else {
        ((total_lines as f32 * progress).ceil() as usize).clamp(1, total_lines)
    };

    // Build real transcript viewport from `active_replay.preview_lines`
    let mut viewport = div()
        .id("replay-viewport-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .m(px(14.0))
        .p(px(14.0))
        .gap(px(4.0))
        .rounded(px(10.0))
        .bg(tokens.bg_base)
        .border_1()
        .border_color(tokens.border_subtle)
        .font_family(FONT_MONO)
        .text_size(px(ws.core.effects.font_size_px))
        .overflow_y_scroll();

    if active_replay.preview_lines.is_empty() {
        viewport = viewport.child(
            div()
                .text_size(px(11.5))
                .text_color(tokens.text_muted)
                .child("No preview output lines stored for this recording."),
        );
    } else {
        viewport = viewport.child(
            div()
                .text_size(px(10.5))
                .text_color(tokens.text_muted)
                .child(format!(
                    "# asciicast v2 · host={} · recorded={} · {} lines",
                    active_replay.host, active_replay.recorded_at, total_lines
                )),
        );
        for line in active_replay.preview_lines.iter().take(visible_count) {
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

    // Extract up to 4 real command markers from lines starting with `$ `
    let real_markers: Vec<(String, f32)> = active_replay
        .preview_lines
        .iter()
        .enumerate()
        .filter_map(|(i, line)| {
            let cmd = line.trim_start().strip_prefix("$ ")?.trim();
            if cmd.is_empty() {
                return None;
            }
            let pos = if total_lines <= 1 {
                1.0
            } else {
                ((i + 1) as f32 / total_lines as f32).clamp(0.05, 1.0)
            };
            let short = if cmd.chars().count() > 26 {
                let prefix: String = cmd.chars().take(23).collect();
                format!("{prefix}...")
            } else {
                cmd.to_string()
            };
            Some((short, pos))
        })
        .take(4)
        .collect();

    let mut controls = div()
        .flex()
        .flex_col()
        .px(px(16.0))
        .pb(px(14.0))
        .gap(px(10.0))
        .flex_shrink_0()
        .child(
            div()
                .w_full()
                .h(px(5.0))
                .rounded_full()
                .bg(tokens.tint(tokens.text_primary, 0.08))
                .child(
                    div()
                        .h_full()
                        .w(relative(progress.max(0.02)))
                        .rounded_full()
                        .bg(tokens.accent_sage),
                ),
        );

    if !real_markers.is_empty() {
        let mut markers_row = div()
            .flex()
            .flex_row()
            .items_center()
            .flex_wrap()
            .gap(px(6.0));
        for (idx, (label, pos)) in real_markers.into_iter().enumerate() {
            let hover_wash = tokens.hover_wash();
            markers_row = markers_row.child(
                div()
                    .id(("replay-marker", idx))
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .px(px(8.0))
                    .py(px(3.5))
                    .rounded(px(6.0))
                    .bg(tokens.tint(tokens.accent_sage, 0.10))
                    .border_1()
                    .border_color(tokens.tint(tokens.accent_sage, 0.26))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_wash))
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.replay_progress = pos;
                        cx.notify();
                    }))
                    .child(status_dot(tokens.accent_sage, 4.5))
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(10.0))
                            .text_color(tokens.accent_sage)
                            .child(label),
                    ),
            );
        }
        controls = controls.child(markers_row);
    }

    controls = controls.child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        primary_cta_button(
                            "replay-play-toggle",
                            if playing { "Pause" } else { "Play" },
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.replay_playing = !this.replay_playing;
                            if this.replay_playing && this.replay_progress >= 0.99 {
                                this.replay_progress = 0.0;
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        ghost_button("replay-step-back", "-10%", tokens.text_secondary, tokens)
                            .on_click(cx.listener(|this, _ev, _window, cx| {
                                this.replay_progress = (this.replay_progress - 0.1).max(0.0);
                                cx.notify();
                            })),
                    )
                    .child(
                        ghost_button("replay-step-fwd", "+10%", tokens.text_secondary, tokens)
                            .on_click(cx.listener(|this, _ev, _window, cx| {
                                this.replay_progress = (this.replay_progress + 0.1).min(1.0);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .font_family(FONT_MONO)
                    .text_size(px(11.0))
                    .text_color(tokens.text_muted)
                    .child(format!(
                        "{} / {}",
                        format_duration(current_sec),
                        format_duration(duration_secs)
                    )),
            ),
    );

    div()
        .flex()
        .flex_row()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(16.0))
        .py(px(8.0))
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
                .child(list),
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
                            primary_cta_button("replay-export-md", "Export Runbook (MD)", tokens)
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
                                    match this.core.export_replay_runbook(selected_idx) {
                                        Ok((path, runbook)) => {
                                            this.push_toast(format!(
                                                "Saved {} ({} snippets, {} redacted)",
                                                path.display(),
                                                runbook.snippets.len(),
                                                runbook.redactions_applied
                                            ));
                                        }
                                        Err(err) => {
                                            this.push_toast(format!(
                                                "Runbook export failed: {err}"
                                            ));
                                        }
                                    }
                                    cx.notify();
                                })),
                        ),
                )
                .child(viewport)
                .child(controls),
        )
        .into_any_element()
}

fn render_empty_replays(tokens: &PaletteTokens) -> AnyElement {
    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .p(px(32.0))
        .gap(px(14.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .w(px(48.0))
                .h(px(48.0))
                .rounded(px(14.0))
                .bg(tokens.tint(tokens.accent_sage, 0.12))
                .border_1()
                .border_color(tokens.tint(tokens.accent_sage, 0.30))
                .child(icon("play", 22.0, tokens.accent_sage)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child("No session recordings yet"),
                )
                .child(
                    div()
                        .max_w(px(480.0))
                        .text_size(px(12.0))
                        .text_color(tokens.text_secondary)
                        .child(
                            "Record any SSH session into a local asciicast v2 file to replay terminal output and export redacted Markdown runbooks.",
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .px(px(14.0))
                .py(px(9.0))
                .rounded(px(9.0))
                .bg(tokens.bg_base)
                .border_1()
                .border_color(tokens.border_subtle)
                .child(icon("terminal", 13.0, tokens.accent_sage))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.5))
                        .text_color(tokens.text_primary)
                        .child("bssh connect <host> --record"),
                ),
        )
        .into_any_element()
}

fn format_duration(secs: u64) -> String {
    format!("{:02}:{:02}", secs / 60, secs % 60)
}
