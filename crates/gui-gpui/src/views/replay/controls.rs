//! Replay transport controls: play/pause, speed, scrubber, markers, and export.

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, primary_cta_button, status_dot};
use crate::theme_bridge::{FONT_MONO, PaletteTokens};

use super::{SCRUB_SEGMENTS, SPEED_OPTIONS, format_duration, truncate_label};

pub(super) fn render_replay_controls(
    ws: &BsshWorkspace,
    selected_idx: usize,
    progress: f32,
    current_sec: u64,
    duration_secs: f64,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_replay = &ws.core.replays[selected_idx];
    let playing = ws.replay_playing;
    let active_speed = ws.replay_speed;
    let hover_wash = tokens.hover_wash();

    let filled_segments = ((progress * SCRUB_SEGMENTS as f32).round() as usize).min(SCRUB_SEGMENTS);
    let mut scrubber = div()
        .flex()
        .flex_row()
        .items_center()
        .w_full()
        .h(px(14.0))
        .gap(px(1.5))
        .cursor_pointer();
    for seg in 0..SCRUB_SEGMENTS {
        let target = if seg == 0 {
            0.0
        } else {
            (seg + 1) as f32 / SCRUB_SEGMENTS as f32
        };
        let is_filled = seg < filled_segments || (seg == 0 && progress > 0.0);
        let fill_color = if is_filled {
            tokens.accent_sage
        } else {
            tokens.tint(tokens.text_primary, 0.10)
        };
        let hover_color = tokens.tint(tokens.accent_sage, 0.65);
        scrubber = scrubber.child(
            div()
                .id(("replay-scrub-seg", seg))
                .flex_1()
                .h(px(6.0))
                .rounded(px(2.0))
                .bg(fill_color)
                .hover(move |s| s.bg(hover_color))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    if !this.core.replay_player.is_loaded() {
                        let _ = this.core.load_replay_into_player(selected_idx);
                    }
                    this.core.replay_player.seek(target);
                    this.replay_progress = target;
                    cx.notify();
                })),
        );
    }

    let markers = collect_markers(ws, active_replay, duration_secs);

    let mut speed_chips = div().flex().flex_row().items_center().gap(px(4.0));
    for (idx, (label, speed)) in SPEED_OPTIONS.iter().enumerate() {
        let speed_val = *speed;
        let is_active = (active_speed - speed_val).abs() < 0.05;
        speed_chips = speed_chips.child(
            div()
                .id(("replay-speed", idx))
                .px(px(7.0))
                .py(px(3.5))
                .rounded(px(6.0))
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .bg(if is_active {
                    tokens.tint(tokens.accent_sage, 0.16)
                } else {
                    tokens.tint(tokens.text_primary, 0.05)
                })
                .border_1()
                .border_color(if is_active {
                    tokens.accent_sage
                } else {
                    tokens.border_subtle
                })
                .text_color(if is_active {
                    tokens.accent_sage
                } else {
                    tokens.text_muted
                })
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
        .gap(px(9.0))
        .flex_shrink_0()
        .child(scrubber);

    if !markers.is_empty() {
        let mut markers_row = div()
            .flex()
            .flex_row()
            .items_center()
            .flex_wrap()
            .gap(px(6.0));
        for (idx, (label, pos)) in markers.into_iter().enumerate() {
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
                        if !this.core.replay_player.is_loaded() {
                            let _ = this.core.load_replay_into_player(selected_idx);
                        }
                        this.core.replay_player.seek(pos);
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
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            primary_cta_button(
                                "replay-play-toggle",
                                if playing { "Pause" } else { "Play" },
                                tokens,
                            )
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
                            ghost_button("replay-step-back", "-10%", tokens.text_secondary, tokens)
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
                                    if !this.core.replay_player.is_loaded() {
                                        let _ = this.core.load_replay_into_player(selected_idx);
                                    }
                                    let next = (this.replay_progress - 0.1).max(0.0);
                                    this.core.replay_player.seek(next);
                                    this.replay_progress = next;
                                    cx.notify();
                                })),
                        )
                        .child(
                            ghost_button("replay-step-fwd", "+10%", tokens.text_secondary, tokens)
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
                                    if !this.core.replay_player.is_loaded() {
                                        let _ = this.core.load_replay_into_player(selected_idx);
                                    }
                                    let next = (this.replay_progress + 0.1).min(1.0);
                                    this.core.replay_player.seek(next);
                                    this.replay_progress = next;
                                    cx.notify();
                                })),
                        )
                        .child(speed_chips),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(tokens.text_muted)
                        .child(format!(
                            "{} / {}",
                            format_duration(current_sec),
                            format_duration(duration_secs.max(0.0).round() as u64)
                        )),
                ),
        )
        .into_any_element()
}

pub(super) fn collect_markers(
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
            .take(6)
            .map(|m| {
                let frac = if duration_secs > 0.0 {
                    (m.timestamp_secs / duration_secs).clamp(0.0, 1.0) as f32
                } else {
                    0.0
                };
                let label = format!(
                    "{} {}",
                    format_duration(m.timestamp_secs.max(0.0) as u64),
                    truncate_label(&m.label, 22)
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
                (truncate_label(cmd, 24), pos)
            })
        })
        .take(4)
        .collect()
}
