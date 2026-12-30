//! Connection Session History table with status filters, search, and jump-to-replay.

use std::sync::Arc;

use bssh_gui_core::app_core::SessionHistoryItem;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px, uniform_list};

use super::format_duration;
use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, sculpted_card, section_eyebrow, status_dot, tinted_button,
};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

/// Renders the Connection History tab inside the Replay workspace.
pub(super) fn render_history_panel(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let filter = ws.history_filter.min(2);
    let query = ws.history_search_field.value.trim().to_ascii_lowercase();

    let filtered: Arc<Vec<SessionHistoryItem>> = Arc::new(
        ws.core
            .session_history
            .iter()
            .filter(|item| match filter {
                1 => item.exit_code == Some(0),
                2 => item.exit_code.is_some_and(|c| c != 0),
                _ => true,
            })
            .filter(|item| {
                query.is_empty()
                    || item.host.to_ascii_lowercase().contains(&query)
                    || item.started_at.to_ascii_lowercase().contains(&query)
            })
            .cloned()
            .collect(),
    );

    let toolbar = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .px(px(14.0))
        .py(px(10.0))
        .border_b_1()
        .border_color(tokens.border_subtle)
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .flex_1()
                .min_w_0()
                .child(
                    div().w(px(260.0)).max_w(px(320.0)).child(
                        render_text_field(
                            "history-search-input",
                            &ws.history_search_field,
                            ws.history_search_focused,
                            Some("search"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.history_search_focused = true;
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
                )
                .child(render_filter_chips(filter, tokens, cx)),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(pill_chip(
                    format!("{} shown", filtered.len()),
                    tokens.text_secondary,
                    tokens,
                ))
                .child(
                    ghost_button(
                        "history-refresh-btn",
                        "Refresh",
                        tokens.text_secondary,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.core.reload_from_db();
                        this.push_toast("Refreshed connection history");
                        cx.notify();
                    })),
                ),
        );

    let table_header = div()
        .flex()
        .flex_row()
        .items_center()
        .px(px(14.0))
        .py(px(7.0))
        .gap(px(10.0))
        .border_b_1()
        .border_color(tokens.border_subtle)
        .bg(tokens.tint(tokens.bg_base, 0.45))
        .flex_shrink_0()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(section_eyebrow("HOST", tokens)),
        )
        .child(div().w(px(160.0)).child(section_eyebrow("STARTED", tokens)))
        .child(div().w(px(84.0)).child(section_eyebrow("DURATION", tokens)))
        .child(div().w(px(88.0)).child(section_eyebrow("STATUS", tokens)))
        .child(
            div()
                .w(px(116.0))
                .flex()
                .justify_end()
                .child(section_eyebrow("REPLAY", tokens)),
        );

    let rows: AnyElement = if filtered.is_empty() {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .py(px(40.0))
            .gap(px(8.0))
            .child(icon("terminal", 20.0, tokens.text_muted))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens.text_primary)
                    .child("No matching sessions"),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(tokens.text_muted)
                    .text_center()
                    .child("Completed SSH connections will appear here."),
            )
            .into_any_element()
    } else {
        let tokens_copy = *tokens;
        let items_ref = Arc::clone(&filtered);
        uniform_list(
            "history-table-scroll",
            filtered.len(),
            cx.processor(move |_ws, range: std::ops::Range<usize>, _window, cx| {
                let mut out = Vec::with_capacity(range.len());
                for idx in range {
                    let Some(item) = items_ref.get(idx) else {
                        continue;
                    };
                    let (status_label, status_color) = match item.exit_code {
                        Some(0) => ("exit 0".to_string(), tokens_copy.status_ok),
                        Some(code) => (format!("exit {code}"), tokens_copy.status_err),
                        None => ("active".to_string(), tokens_copy.accent_steel),
                    };
                    let recording_path = item.recording_path.clone();

                    out.push(
                        div()
                            .id(("history-row", idx))
                            .flex()
                            .flex_row()
                            .items_center()
                            .h(px(40.0))
                            .w_full()
                            .px(px(14.0))
                            .gap(px(10.0))
                            .border_b_1()
                            .border_color(tokens_copy.tint(tokens_copy.border_subtle, 0.65))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(7.0))
                                    .flex_1()
                                    .min_w_0()
                                    .child(status_dot(status_color, 5.0))
                                    .child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(tokens_copy.text_primary)
                                            .truncate()
                                            .child(item.host.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(160.0))
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.5))
                                    .text_color(tokens_copy.text_secondary)
                                    .truncate()
                                    .child(item.started_at.clone()),
                            )
                            .child(
                                div()
                                    .w(px(84.0))
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.5))
                                    .text_color(tokens_copy.text_secondary)
                                    .child(format_duration(item.duration_secs)),
                            )
                            .child(div().w(px(88.0)).font_family(FONT_MONO).child(pill_chip(
                                status_label,
                                status_color,
                                &tokens_copy,
                            )))
                            .child(div().w(px(116.0)).flex().justify_end().when_some(
                                recording_path,
                                |cell, path| {
                                    cell.child(
                                        tinted_button(
                                            ("history-open-replay", idx),
                                            "Open Replay",
                                            tokens_copy.accent_sage,
                                            &tokens_copy,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _ev, _window, cx| {
                                                if let Some(pos) =
                                                    this.core.replays.iter().position(|r| {
                                                        r.cast_path.as_ref() == Some(&path)
                                                    })
                                                {
                                                    this.selected_replay_index = pos;
                                                    this.replay_tab = 0;
                                                    this.replay_progress = 0.0;
                                                    this.replay_playing = false;
                                                    let _ = this.core.load_replay_into_player(pos);
                                                } else {
                                                    this.replay_tab = 0;
                                                    this.push_toast(
                                                        "Recording not found in replay list",
                                                    );
                                                }
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                },
                            )),
                    );
                }
                out
            }),
        )
        .flex_1()
        .min_h_0()
        .w_full()
        .into_any_element()
    };

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_hidden()
        .child(toolbar)
        .child(table_header)
        .child(rows)
        .into_any_element()
}

fn render_filter_chips(
    active: usize,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let options = [
        (0usize, "All", tokens.accent_steel),
        (1usize, "OK", tokens.status_ok),
        (2usize, "Failed", tokens.status_err),
    ];

    let hover_wash = tokens.hover_wash();
    let mut row = div().flex().flex_row().items_center().gap(px(4.0));
    for (idx, label, color) in options {
        let is_active = active == idx;
        row = row.child(
            div()
                .id(("history-filter", idx))
                .px(px(9.0))
                .py(px(4.5))
                .rounded(px(6.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .bg(if is_active {
                    tokens.tint(color, 0.16)
                } else {
                    tokens.tint(tokens.text_primary, 0.04)
                })
                .border_1()
                .border_color(if is_active {
                    tokens.tint(color, 0.42)
                } else {
                    tokens.border_subtle
                })
                .text_color(if is_active { color } else { tokens.text_muted })
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.history_filter = idx;
                    cx.notify();
                }))
                .child(label),
        );
    }

    row.into_any_element()
}
