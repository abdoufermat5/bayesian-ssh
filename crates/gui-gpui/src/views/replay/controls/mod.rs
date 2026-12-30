//! Replay transport controls: smooth clickable scrubber, command markers, transport & speed.

mod scrubber;

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, primary_cta_button, status_dot};
use crate::theme_bridge::{FONT_MONO, PaletteTokens};

use super::{
    SPEED_OPTIONS, format_duration_precise, format_playback_clock, record_loaded_duration,
    truncate_label,
};
use scrubber::ReplayScrubTrack;

pub(in crate::views::replay) fn render_replay_controls(
    ws: &BsshWorkspace,
    selected_idx: usize,
    progress: f32,
    current_time_secs: f64,
    duration_secs: f64,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_replay = &ws.core.replays[selected_idx];
    let entry_id = active_replay.id;
    let has_content = ws.core.replay_player.has_frames()
        || !active_replay.preview_lines.is_empty()
        || active_replay.cast_path.is_some();
    let playing = ws.replay_playing;
    let active_speed = ws.replay_speed;
    let hover_wash = tokens.hover_wash();

    let markers = collect_markers(ws, active_replay, duration_secs);
    let marker_positions: Vec<f32> = markers.iter().map(|(_, pos)| *pos).collect();

    let scrubber = ReplayScrubTrack {
        workspace: cx.entity(),
        selected_idx,
        progress: progress.clamp(0.0, 1.0),
        marker_positions,
        tokens: *tokens,
    };

    let mut speed_chips = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(3.0))
        .p(px(2.5))
        .rounded(px(7.0))
        .bg(tokens.tint(tokens.bg_base, 0.55))
        .border_1()
        .border_color(tokens.border_subtle)
        .flex_shrink_0();
    for (idx, (label, speed)) in SPEED_OPTIONS.iter().enumerate() {
        let speed_val = *speed;
        let is_active = (active_speed - speed_val).abs() < 0.05;
        speed_chips = speed_chips.child(
            div()
                .id(("replay-speed", idx))
                .px(px(7.0))
                .py(px(3.0))
                .rounded(px(5.0))
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .bg(if is_active {
                    tokens.tint(tokens.accent_sage, 0.18)
                } else {
                    tokens.tint(tokens.text_primary, 0.0)
                })
                .border_1()
                .border_color(if is_active {
                    tokens.tint(tokens.accent_sage, 0.45)
                } else {
                    tokens.tint(tokens.border_subtle, 0.0)
                })
                .text_color(if is_active {
                    tokens.accent_sage
                } else {
                    tokens.text_muted
                })
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.replay_speed = speed_val;
                    this.core.replay_player.set_speed(speed_val);
                    cx.notify();
                }))
                .child(*label),
        );
    }

    let mut controls = div()
        .flex()
        .flex_col()
        .px(px(16.0))
        .pb(px(14.0))
        .gap(px(8.0))
        .flex_shrink_0()
        .child(scrubber);

    if !markers.is_empty() {
        let mut markers_row = div()
            .id("replay-markers-scroll")
            .flex()
            .flex_row()
            .items_center()
            .w_full()
            .gap(px(6.0))
            .overflow_x_scroll()
            .flex_shrink_0();
        for (idx, (label, pos)) in markers.into_iter().enumerate() {
            markers_row = markers_row.child(
                div()
                    .id(("replay-marker", idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_shrink_0()
                    .whitespace_nowrap()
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
                        seek_workspace(this, selected_idx, pos);
                        cx.notify();
                    }))
                    .child(status_dot(tokens.accent_sage, 4.5))
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(10.0))
                            .text_color(tokens.accent_sage)
                            .whitespace_nowrap()
                            .child(label),
                    ),
            );
        }
        controls = controls.child(markers_row);
    }

    let clock_label = format_playback_clock(current_time_secs, duration_secs, has_content);

    controls
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            ghost_button("replay-restart", "|◀", tokens.text_secondary, tokens)
                                .font_family(FONT_MONO)
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
                                    seek_workspace(this, selected_idx, 0.0);
                                    cx.notify();
                                })),
                        )
                        .child(
                            ghost_button("replay-step-back", "-10%", tokens.text_secondary, tokens)
                                .font_family(FONT_MONO)
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
                                    let next = (this.replay_progress - 0.1).max(0.0);
                                    seek_workspace(this, selected_idx, next);
                                    cx.notify();
                                })),
                        )
                        .child(
                            primary_cta_button(
                                "replay-play-toggle",
                                if playing { "Pause" } else { "Play" },
                                tokens,
                            )
                            .min_w(px(74.0))
                            .on_click(cx.listener(
                                move |this, _ev, _window, cx| {
                                    if !this.core.replay_player.is_loaded() {
                                        if let Err(err) =
                                            this.core.load_replay_into_player(selected_idx)
                                        {
                                            this.push_toast(format!(
                                                "Load recording failed: {err}"
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        this.core.replay_player.set_speed(this.replay_speed);
                                        record_loaded_duration(
                                            entry_id,
                                            this.core.replay_player.duration_secs(),
                                        );
                                    }
                                    this.replay_playing = !this.replay_playing;
                                    if this.replay_playing
                                        && this.core.replay_player.progress_fraction() >= 0.99
                                    {
                                        this.core.replay_player.seek(0.0);
                                        this.replay_progress = 0.0;
                                    }
                                    this.wake_animations();
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            ghost_button("replay-step-fwd", "+10%", tokens.text_secondary, tokens)
                                .font_family(FONT_MONO)
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
                                    let next = (this.replay_progress + 0.1).min(1.0);
                                    seek_workspace(this, selected_idx, next);
                                    cx.notify();
                                })),
                        )
                        .child(speed_chips),
                )
                .child(
                    div()
                        .min_w(px(108.0))
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(tokens.tint(tokens.bg_base, 0.55))
                        .border_1()
                        .border_color(tokens.border_subtle)
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_secondary)
                        .text_center()
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child(clock_label),
                ),
        )
        .into_any_element()
}

pub(super) fn seek_workspace(ws: &mut BsshWorkspace, selected_idx: usize, fraction: f32) {
    let clamped = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if !ws.core.replay_player.is_loaded() && ws.core.load_replay_into_player(selected_idx).is_ok() {
        ws.core.replay_player.set_speed(ws.replay_speed);
        if let Some(entry) = ws.core.replays.get(selected_idx) {
            record_loaded_duration(entry.id, ws.core.replay_player.duration_secs());
        }
    }
    ws.core.replay_player.seek(clamped);
    ws.replay_progress = clamped;
}

pub(in crate::views::replay) fn collect_markers(
    ws: &BsshWorkspace,
    active_replay: &bssh_gui_core::app_core::ReplayEntry,
    duration_secs: f64,
) -> Vec<(String, f32)> {
    if ws.core.replay_player.is_loaded() && !ws.core.replay_player.markers().is_empty() {
        return ws
            .core
            .replay_player
            .markers()
            .iter()
            .take(12)
            .map(|m| {
                let frac = if duration_secs > 0.0 {
                    (m.timestamp_secs / duration_secs).clamp(0.0, 1.0) as f32
                } else {
                    0.0
                };
                let label = format!(
                    "{} {}",
                    format_duration_precise(m.timestamp_secs),
                    truncate_label(&m.label, 24)
                );
                (label, frac)
            })
            .collect();
    }

    let total = active_replay.preview_lines.len().max(1);
    active_replay
        .preview_lines
        .iter()
        .enumerate()
        .filter_map(|(i, line)| {
            let cmd = line.trim_start().strip_prefix("$ ")?.trim();
            (!cmd.is_empty()).then(|| {
                let pos = ((i + 1) as f32 / total as f32).clamp(0.05, 1.0);
                (truncate_label(cmd, 26), pos)
            })
        })
        .take(8)
        .collect()
}
