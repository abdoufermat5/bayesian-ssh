//! Signed Asciicast Replay Player, Connection History & Runbook Exporter (`WorkspaceMode::Replay`).

mod controls;
mod history_panel;
mod player;

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{pill_chip, sculpted_card};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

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
        player::render_recordings_tab(ws, tokens, cx)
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

pub(super) fn render_empty_replays(tokens: &PaletteTokens) -> AnyElement {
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
