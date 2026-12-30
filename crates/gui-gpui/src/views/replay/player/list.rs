//! Replay recording filter bar and scrollable recording list.

use std::sync::Arc;

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px, uniform_list};

use super::super::{
    ReplayFilter, format_entry_duration, format_replay_title, record_loaded_duration,
    replay_kind_badge, set_replay_filter,
};
use crate::app::BsshWorkspace;
use crate::components::badges::ghost_button;
use crate::components::tooltip::text_tooltip;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_filter_bar(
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

pub(super) fn render_recording_list(
    ws: &BsshWorkspace,
    selected_idx: usize,
    filter: ReplayFilter,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let filtered_indices: Arc<Vec<usize>> = Arc::new(
        ws.core
            .replays
            .iter()
            .enumerate()
            .filter_map(|(idx, entry)| {
                let (is_ai, _) = format_replay_title(&entry.host);
                matches_filter(is_ai, filter).then_some(idx)
            })
            .collect(),
    );

    if filtered_indices.is_empty() {
        let empty_msg = match filter {
            ReplayFilter::Ssh => "No SSH session recordings yet",
            ReplayFilter::Ai => "No AI command recordings yet",
            ReplayFilter::All => "No recordings available",
        };
        return div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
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
                    .text_center()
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
            )
            .into_any_element();
    }

    let tokens_copy = *tokens;
    let indices_ref = Arc::clone(&filtered_indices);
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(10.0))
        .overflow_hidden()
        .child(
            uniform_list(
                "replay-list-scroll",
                filtered_indices.len(),
                cx.processor(move |ws, range: std::ops::Range<usize>, _window, cx| {
                    let hover_wash = tokens_copy.hover_wash();
                    let mut out = Vec::with_capacity(range.len());
                    for row_idx in range {
                        let Some(&idx) = indices_ref.get(row_idx) else {
                            continue;
                        };
                        let Some(entry) = ws.core.replays.get(idx) else {
                            continue;
                        };
                        let (is_ai, display_title) = format_replay_title(&entry.host);
                        let is_selected = idx == selected_idx;
                        let entry_id = entry.id;
                        let duration_label = format_entry_duration(entry);
                        let pqc_badge = if entry.pqc_signed {
                            div()
                                .id(("replay-pq-badge", idx))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(3.0))
                                .px(px(5.0))
                                .py(px(1.5))
                                .rounded(px(4.0))
                                .bg(tokens_copy.tint(tokens_copy.status_ok, 0.14))
                                .border_1()
                                .border_color(tokens_copy.tint(tokens_copy.status_ok, 0.34))
                                .flex_shrink_0()
                                .tooltip(text_tooltip(
                                    "Post-quantum signed session recording",
                                    &tokens_copy,
                                ))
                                .child(icon("shield", 9.5, tokens_copy.status_ok))
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(9.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens_copy.status_ok)
                                        .child("PQ"),
                                )
                                .into_any_element()
                        } else {
                            div()
                                .id(("replay-std-badge", idx))
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(18.0))
                                .h(px(16.0))
                                .rounded(px(4.0))
                                .bg(tokens_copy.tint(tokens_copy.text_muted, 0.10))
                                .flex_shrink_0()
                                .tooltip(text_tooltip("Unsigned classical recording", &tokens_copy))
                                .child(icon("shield", 9.5, tokens_copy.text_muted))
                                .into_any_element()
                        };

                        out.push(
                            div().h(px(64.0)).pb(px(6.0)).w_full().child(
                                div()
                                    .id(("replay-row", idx))
                                    .flex()
                                    .flex_col()
                                    .justify_center()
                                    .h_full()
                                    .w_full()
                                    .px(px(10.0))
                                    .py(px(8.0))
                                    .gap(px(5.0))
                                    .rounded(px(9.0))
                                    .bg(if is_selected {
                                        tokens_copy.bg_elevated
                                    } else {
                                        tokens_copy.tint(tokens_copy.bg_base, 0.48)
                                    })
                                    .border_1()
                                    .border_color(if is_selected {
                                        if is_ai {
                                            tokens_copy.ai_amber
                                        } else {
                                            tokens_copy.accent_sage
                                        }
                                    } else {
                                        tokens_copy.border_subtle
                                    })
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(hover_wash))
                                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                                        this.selected_replay_index = idx;
                                        this.replay_progress = 0.0;
                                        this.replay_playing = false;
                                        if let Err(err) = this.core.load_replay_into_player(idx) {
                                            this.push_toast(format!(
                                                "Unable to load recording: {err}"
                                            ));
                                        } else {
                                            this.core.replay_player.set_speed(this.replay_speed);
                                            record_loaded_duration(
                                                entry_id,
                                                this.core.replay_player.duration_secs(),
                                            );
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
                                                    .child(replay_kind_badge(is_ai, &tokens_copy))
                                                    .child(
                                                        div()
                                                            .font_family(FONT_MONO)
                                                            .text_size(px(11.0))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(tokens_copy.text_primary)
                                                            .truncate()
                                                            .child(display_title),
                                                    ),
                                            )
                                            .child(pqc_badge),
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
                                                    .text_color(tokens_copy.text_muted)
                                                    .truncate()
                                                    .child(entry.recorded_at.clone()),
                                            )
                                            .child(
                                                div()
                                                    .font_family(FONT_MONO)
                                                    .text_size(px(10.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(tokens_copy.text_secondary)
                                                    .whitespace_nowrap()
                                                    .flex_shrink_0()
                                                    .child(duration_label),
                                            ),
                                    ),
                            ),
                        );
                    }
                    out
                }),
            )
            .flex_1()
            .min_h_0()
            .w_full(),
        )
        .into_any_element()
}
