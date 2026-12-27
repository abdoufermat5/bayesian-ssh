//! Signed Asciicast Replay & Runbook Exporter (`WorkspaceMode::Replay`, Penpot 06.B & 07.D).
//!
//! Includes timeline scrubber, clickable command markers, signature verification badge,
//! and 1-click `Export Runbook (MD)` action.

use bssh_gui_core::events::PqcBadge;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px, relative};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, pqc_badge, primary_cta_button, sculpted_card, section_eyebrow,
    status_dot,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens};

const MARKERS: [(&str, f32, bool); 4] = [
    ("systemctl status", 0.14, true),
    ("pg_isready", 0.36, true),
    ("tail pg.log", 0.58, false),
    ("reload scram", 0.84, true),
];

/// Renders the signed asciicast replay player and runbook export stage.
pub fn render_replay(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let replays = &ws.core.replays;
    let selected_idx = ws
        .selected_replay_index
        .min(replays.len().saturating_sub(1));
    let active_replay = replays.get(selected_idx);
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
                    tokens.tint(tokens.bg_base, 0.46)
                })
                .border_1()
                .border_color(if is_selected {
                    tokens.accent_sage
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.selected_replay_index = idx;
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_primary)
                                .truncate()
                                .child(entry.host.clone()),
                        )
                        .child(status_dot(
                            if entry.pqc_signed {
                                tokens.status_ok
                            } else {
                                tokens.ai_amber
                            },
                            5.5,
                        )),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(tokens.text_muted)
                        .child(format!("{} · {}s", entry.recorded_at, entry.duration_secs)),
                ),
        );
    }

    let (title, host, duration_secs) = active_replay
        .map(|r| {
            (
                format!("{} · {}", r.host, r.recorded_at),
                r.host.clone(),
                r.duration_secs,
            )
        })
        .unwrap_or_else(|| {
            (
                "prod-db-scram-remediation.cast".to_string(),
                "prod-db-01".to_string(),
                148,
            )
        });
    let current_sec = (duration_secs as f32 * progress).round() as u64;
    let pq_badge = PqcBadge::PostQuantum {
        algorithm: "mlkem768x25519-sha256".to_string(),
    };

    let mut markers_row = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .w_full()
        .gap(px(8.0));
    for (idx, (label, pos, ok)) in MARKERS.into_iter().enumerate() {
        let color = if ok {
            tokens.status_ok
        } else {
            tokens.status_err
        };
        markers_row = markers_row.child(
            div()
                .id(("replay-marker", idx))
                .flex()
                .items_center()
                .gap(px(5.0))
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .bg(tokens.tint(color, 0.12))
                .border_1()
                .border_color(tokens.tint(color, 0.30))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.replay_progress = pos;
                    cx.notify();
                }))
                .child(status_dot(color, 5.0))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(color)
                        .child(label),
                ),
        );
    }

    div()
        .flex()
        .flex_row()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(14.0))
        .py(px(6.0))
        .gap(px(12.0))
        .child(
            sculpted_card(tokens)
                .flex()
                .flex_col()
                .w(px(290.0))
                .flex_shrink_0()
                .min_h_0()
                .overflow_hidden()
                .child(
                    div()
                        .px(px(14.0))
                        .py(px(10.0))
                        .border_b_1()
                        .border_color(tokens.border_subtle)
                        .child(section_eyebrow("SIGNED RECORDINGS", tokens)),
                )
                .child(list),
        )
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
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_primary)
                                        .child(title),
                                )
                                .child(pill_chip("ML-DSA-65 Verified", tokens.status_ok, tokens))
                                .child(pqc_badge(&pq_badge, tokens)),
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
                .child(
                    // Monospace replay viewport
                    div()
                        .id("replay-viewport-scroll")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .m(px(14.0))
                        .p(px(14.0))
                        .gap(px(5.0))
                        .rounded(px(10.0))
                        .bg(tokens.bg_base)
                        .border_1()
                        .border_color(tokens.border_subtle)
                        .font_family(FONT_MONO)
                        .text_size(px(ws.core.effects.font_size_px))
                        .overflow_y_scroll()
                        .child(
                            div()
                                .text_color(tokens.text_muted)
                                .child(format!("# asciicast v2 · host={host} · signed=true")),
                        )
                        .child(
                            div().text_color(tokens.accent_sage).child(
                                "bssh@prod-db-01:~$ systemctl status postgresql@16 --no-pager",
                            ),
                        )
                        .child(
                            div().text_color(tokens.text_secondary).child(
                                "● postgresql@16.service - active (running) since 00:42:11 UTC",
                            ),
                        )
                        .child(
                            div()
                                .text_color(tokens.status_err)
                                .child("ERR [133;D exit 1] analytics_ro SCRAM mismatch detected"),
                        )
                        .child(div().text_color(tokens.status_ok).child(
                            "OK  [133;D exit 0] pg_hba.conf updated & reloaded via AI Jail #104",
                        )),
                )
                .child(
                    // Timeline scrubber & controls
                    div()
                        .flex()
                        .flex_col()
                        .px(px(16.0))
                        .pb(px(14.0))
                        .gap(px(10.0))
                        .flex_shrink_0()
                        .child(
                            div()
                                .w_full()
                                .h(px(6.0))
                                .rounded_full()
                                .bg(tokens.tint(tokens.text_primary, 0.08))
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(progress.max(0.04)))
                                        .rounded_full()
                                        .bg(tokens.accent_sage),
                                ),
                        )
                        .child(markers_row)
                        .child(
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
                                            .on_click(
                                                cx.listener(|this, _ev, _window, cx| {
                                                    this.replay_playing = !this.replay_playing;
                                                    cx.notify();
                                                }),
                                            ),
                                        )
                                        .child(
                                            ghost_button(
                                                "replay-step-back",
                                                "-10s",
                                                tokens.text_secondary,
                                                tokens,
                                            )
                                            .on_click(
                                                cx.listener(|this, _ev, _window, cx| {
                                                    this.replay_progress =
                                                        (this.replay_progress - 0.1).max(0.0);
                                                    cx.notify();
                                                }),
                                            ),
                                        )
                                        .child(
                                            ghost_button(
                                                "replay-step-fwd",
                                                "+10s",
                                                tokens.text_secondary,
                                                tokens,
                                            )
                                            .on_click(
                                                cx.listener(|this, _ev, _window, cx| {
                                                    this.replay_progress =
                                                        (this.replay_progress + 0.1).min(1.0);
                                                    cx.notify();
                                                }),
                                            ),
                                        ),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(11.0))
                                        .text_color(tokens.text_muted)
                                        .child(format!(
                                            "{:02}:{:02} / {:02}:{:02}",
                                            current_sec / 60,
                                            current_sec % 60,
                                            duration_secs / 60,
                                            duration_secs % 60
                                        )),
                                ),
                        ),
                ),
        )
        .into_any_element()
}
