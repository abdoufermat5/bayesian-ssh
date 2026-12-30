//! Signed Asciicast Replay Player, Connection History & Runbook Exporter (`WorkspaceMode::Replay`).

mod controls;
mod history_panel;
mod player;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

use bssh_gui_core::app_core::ReplayEntry;
use bssh_gui_core::replay_player::probe_cast_duration;
use gpui::{AnyElement, Context, Div, FontWeight, div, prelude::*, px};
use uuid::Uuid;

use crate::app::BsshWorkspace;
use crate::components::badges::{pill_chip, sculpted_card};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

const SPEED_OPTIONS: [(&str, f32); 4] = [("0.5×", 0.5), ("1×", 1.0), ("2×", 2.0), ("4×", 4.0)];

/// Sidebar recording category filter (`All` / `SSH` / `AI`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum ReplayFilter {
    All = 0,
    Ssh = 1,
    Ai = 2,
}

static REPLAY_FILTER: AtomicU8 = AtomicU8::new(0);
static LOADED_DURATIONS: OnceLock<Mutex<HashMap<Uuid, f64>>> = OnceLock::new();

pub(super) fn active_replay_filter() -> ReplayFilter {
    match REPLAY_FILTER.load(Ordering::Relaxed) {
        1 => ReplayFilter::Ssh,
        2 => ReplayFilter::Ai,
        _ => ReplayFilter::All,
    }
}

pub(super) fn set_replay_filter(filter: ReplayFilter) {
    REPLAY_FILTER.store(filter as u8, Ordering::Relaxed);
}

fn duration_cache() -> &'static Mutex<HashMap<Uuid, f64>> {
    LOADED_DURATIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

const MAX_LOADED_DURATIONS: usize = 512;

pub(super) fn record_loaded_duration(id: Uuid, duration_secs: f64) {
    if !duration_secs.is_finite() || duration_secs < 0.0 {
        return;
    }
    if let Ok(mut map) = duration_cache().lock() {
        if map.len() >= MAX_LOADED_DURATIONS
            && !map.contains_key(&id)
            && let Some(evict_key) = map.keys().next().copied()
        {
            map.remove(&evict_key);
        }
        map.insert(id, duration_secs);
    }
}

pub(super) fn cached_duration(id: Uuid) -> Option<f64> {
    duration_cache()
        .lock()
        .ok()
        .and_then(|map| map.get(&id).copied())
}

/// Lazily resolves a recording's precise duration in seconds using the in-memory cache,
/// falling back to a one-time disk probe for sub-second recordings truncated to `0u64`.
pub(super) fn resolve_entry_duration_secs(entry: &ReplayEntry) -> f64 {
    if let Some(cached) = cached_duration(entry.id) {
        return cached;
    }
    if entry.duration_secs > 0 {
        return entry.duration_secs as f64;
    }
    if let Some(ref path) = entry.cast_path
        && let Some(probed) = probe_cast_duration(path)
    {
        record_loaded_duration(entry.id, probed);
        return probed;
    }
    0.0
}

/// Formats a sidebar entry's duration without triggering disk I/O across hundreds of rows.
pub(super) fn format_entry_duration(entry: &ReplayEntry) -> String {
    if let Some(exact) = cached_duration(entry.id) {
        if exact > 0.0 {
            return format_duration_precise(exact);
        }
        if !entry.preview_lines.is_empty() || entry.cast_path.is_some() {
            return "<0.1s".to_string();
        }
        return "00:00".to_string();
    }
    if entry.duration_secs > 0 {
        return format_duration(entry.duration_secs);
    }
    if !entry.preview_lines.is_empty() || entry.cast_path.is_some() {
        "<1s".to_string()
    } else {
        "00:00".to_string()
    }
}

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
                .child(div().max_w(px(480.0)).text_size(px(12.0)).text_color(tokens.text_secondary).text_center().child("Record any SSH session into a local asciicast v2 file to replay terminal output and export redacted Markdown runbooks.")),
        )
        .child(
            div().flex().flex_row().items_center().gap(px(8.0)).px(px(14.0)).py(px(9.0)).rounded(px(9.0))
                .bg(tokens.bg_base).border_1().border_color(tokens.border_subtle)
                .child(icon("terminal", 13.0, tokens.accent_sage))
                .child(div().font_family(FONT_MONO).text_size(px(11.5)).text_color(tokens.text_primary).child("bssh connect <host> --record")),
        )
        .into_any_element()
}

/// Compact `AI` (amber) or `SSH` (sage) category pill badge for replay rows and headers.
pub(super) fn replay_kind_badge(is_ai: bool, tokens: &PaletteTokens) -> Div {
    let (label, accent) = if is_ai {
        ("AI", tokens.ai_amber)
    } else {
        ("SSH", tokens.accent_sage)
    };
    div()
        .flex()
        .items_center()
        .justify_center()
        .h(px(18.0))
        .px(px(5.5))
        .rounded(px(4.5))
        .flex_shrink_0()
        .bg(tokens.tint(accent, 0.13))
        .border_1()
        .border_color(tokens.tint(accent, 0.32))
        .font_family(FONT_MONO)
        .text_size(px(9.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(accent)
        .whitespace_nowrap()
        .child(label)
}

/// Parses raw asciicast titles (including AI agent UUID prefixes such as
/// `"ai <uuid> <uuid>: <cmd>"` or `"ai <uuid>: <cmd>"`) into `(is_ai, clean_display_title)`.
pub(super) fn format_replay_title(host: &str) -> (bool, String) {
    let trimmed = host.trim();
    if trimmed.is_empty() {
        return (false, "SSH Session".to_string());
    }

    if let Some(rest) = trimmed
        .strip_prefix("ai ")
        .or_else(|| trimmed.strip_prefix("AI "))
    {
        let rest = rest.trim_start();
        if let Some((prefix, cmd)) = rest.split_once(':') {
            let tokens: Vec<&str> = prefix.split_whitespace().collect();
            if (1..=2).contains(&tokens.len()) && tokens.iter().all(|tok| is_uuid_like(tok)) {
                let clean = collapse_whitespace(cmd);
                let title = if clean.is_empty() {
                    "AI Command".to_string()
                } else {
                    clean
                };
                return (true, title);
            }
        } else {
            let tokens: Vec<&str> = rest.split_whitespace().collect();
            if (1..=2).contains(&tokens.len()) && tokens.iter().all(|tok| is_uuid_like(tok)) {
                return (true, "AI Session".to_string());
            }
        }
    }

    if let Some(after_ai) = trimmed
        .strip_prefix("ai-")
        .or_else(|| trimmed.strip_prefix("AI-"))
        && after_ai.len() >= 36
        && is_uuid_like(&after_ai[..36])
    {
        return (true, format!("AI Run {}", &after_ai[..8]));
    }

    (false, collapse_whitespace(trimmed))
}

fn is_uuid_like(token: &str) -> bool {
    let bytes = token.as_bytes();
    if bytes.len() == 36 {
        return bytes.iter().enumerate().all(|(idx, &b)| match idx {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        });
    }
    bytes.len() == 32 && bytes.iter().all(u8::is_ascii_hexdigit)
}

fn collapse_whitespace(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_label(text: &str, max_chars: usize) -> String {
    if text.chars().count() > max_chars {
        let prefix: String = text.chars().take(max_chars.saturating_sub(3)).collect();
        format!("{prefix}...")
    } else {
        text.to_string()
    }
}

pub(super) fn format_duration(secs: u64) -> String {
    if secs >= 3600 {
        format!(
            "{:02}:{:02}:{:02}",
            secs / 3600,
            (secs % 3600) / 60,
            secs % 60
        )
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

/// Formats fractional durations so sub-second casts show `<0.1s` or `0.4s` instead of `00:00`,
/// while longer sessions format as `MM:SS` or `HH:MM:SS`.
pub(super) fn format_duration_precise(secs: f64) -> String {
    if !secs.is_finite() || secs <= 0.0 {
        return "00:00".to_string();
    }
    if secs < 0.05 {
        return "<0.1s".to_string();
    }
    if secs < 0.95 {
        return format!("{secs:.1}s");
    }
    format_duration(secs.round() as u64)
}

/// Formats a coherent `current / total` playback clock string for the transport bar.
pub(super) fn format_playback_clock(
    current_secs: f64,
    total_secs: f64,
    has_content: bool,
) -> String {
    let cur = if current_secs.is_finite() && current_secs > 0.0 {
        current_secs
    } else {
        0.0
    };
    let total = if total_secs.is_finite() && total_secs > 0.0 {
        total_secs
    } else {
        0.0
    };

    if total <= 0.0 {
        return if has_content {
            if cur > 0.0 {
                "<0.1s / <0.1s".to_string()
            } else {
                "0.0s / <0.1s".to_string()
            }
        } else {
            "00:00 / 00:00".to_string()
        };
    }

    if total < 0.95 {
        let cur_str = if cur <= 0.0 {
            "0.0s".to_string()
        } else {
            format_duration_precise(cur)
        };
        return format!("{cur_str} / {}", format_duration_precise(total));
    }

    let cur_str = if cur <= 0.0 {
        "00:00".to_string()
    } else {
        format_duration_precise(cur)
    };
    format!("{cur_str} / {}", format_duration_precise(total))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_replay_title_parses_ai_uuid_patterns() {
        let (is_ai, title) = format_replay_title(
            "ai d9ae3191-5dde-4b41-b75e-d52173c38f8a 92017fa4-70bc-4c07-8695-d00c2aa9e647: uptime -s; journalctl --list-boots",
        );
        assert!(is_ai);
        assert_eq!(title, "uptime -s; journalctl --list-boots");

        let (is_ai_single, title_single) =
            format_replay_title("ai d9ae3191-5dde-4b41-b75e-d52173c38f8a: systemctl status nginx");
        assert!(is_ai_single);
        assert_eq!(title_single, "systemctl status nginx");

        let (is_ai_stem, title_stem) = format_replay_title(
            "ai-00d87ea0-4b8c-472f-b348-d1faf8b9d3d2-02f6c2f6-7d3c-4012-a3ab-1e0321dbbdf4",
        );
        assert!(is_ai_stem);
        assert_eq!(title_stem, "AI Run 00d87ea0");

        let (is_ai_empty_cmd, title_empty_cmd) =
            format_replay_title("ai d9ae3191-5dde-4b41-b75e-d52173c38f8a:   ");
        assert!(is_ai_empty_cmd);
        assert_eq!(title_empty_cmd, "AI Command");
    }

    #[test]
    fn format_replay_title_preserves_ssh_hosts_without_false_positives() {
        let (is_ai, title) = format_replay_title("prod-db-01.internal");
        assert!(!is_ai);
        assert_eq!(title, "prod-db-01.internal");

        let (is_ai_host, title_host) = format_replay_title("ai-server.internal");
        assert!(!is_ai_host);
        assert_eq!(title_host, "ai-server.internal");

        let (is_ai_label, title_label) = format_replay_title("ai ops: deploy api");
        assert!(!is_ai_label);
        assert_eq!(title_label, "ai ops: deploy api");

        let (is_ai_blank, title_blank) = format_replay_title("   ");
        assert!(!is_ai_blank);
        assert_eq!(title_blank, "SSH Session");
    }

    #[test]
    fn format_duration_precise_handles_sub_second_and_long_sessions() {
        assert_eq!(format_duration_precise(0.0), "00:00");
        assert_eq!(format_duration_precise(-2.5), "00:00");
        assert_eq!(format_duration_precise(f64::NAN), "00:00");
        assert_eq!(format_duration_precise(f64::INFINITY), "00:00");
        assert_eq!(format_duration_precise(0.00003), "<0.1s");
        assert_eq!(format_duration_precise(0.04), "<0.1s");
        assert_eq!(format_duration_precise(0.4), "0.4s");
        assert_eq!(format_duration_precise(0.87), "0.9s");
        assert_eq!(format_duration_precise(1.0), "00:01");
        assert_eq!(format_duration_precise(65.0), "01:05");
        assert_eq!(format_duration_precise(3661.0), "01:01:01");
    }

    #[test]
    fn format_playback_clock_matches_sub_second_and_standard_casts() {
        assert_eq!(format_playback_clock(0.0, 0.4, true), "0.0s / 0.4s");
        assert_eq!(format_playback_clock(0.4, 0.4, true), "0.4s / 0.4s");
        assert_eq!(format_playback_clock(0.0, 0.00003, true), "0.0s / <0.1s");
        assert_eq!(
            format_playback_clock(0.00003, 0.00003, true),
            "<0.1s / <0.1s"
        );
        assert_eq!(format_playback_clock(0.0, 125.0, true), "00:00 / 02:05");
        assert_eq!(format_playback_clock(0.0, 0.0, false), "00:00 / 00:00");
    }
}
