//! Asciicast recordings list and replay viewport rendering.

mod list;
mod viewport;

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::controls::render_replay_controls;
use super::{
    active_replay_filter, format_replay_title, record_loaded_duration, render_empty_replays,
    replay_kind_badge, resolve_entry_duration_secs,
};
use crate::app::BsshWorkspace;
use crate::components::badges::{pill_chip, primary_cta_button, sculpted_card, section_eyebrow};
use crate::components::resize_handle::{ResizeTarget, col_resize_handle};
use crate::theme_bridge::{FONT_MONO, PaletteTokens};

use list::{render_filter_bar, render_recording_list};
use viewport::render_replay_viewport;

pub(in crate::views::replay) fn render_recordings_tab(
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
