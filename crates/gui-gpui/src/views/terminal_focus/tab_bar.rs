//! Inline 34px session tab strip, split-layout selector, and mode toggles for Focus view.

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use gpui::{AnyElement, Context, FontWeight, Rgba, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::status_dot;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_session_tab_bar(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_id = ws.core.active_session_id();
    let sessions = ws.core.sessions.list_sessions();
    let pane_count = ws.focus_pane_count.clamp(1, 3);
    let broadcast_on = ws.core.is_broadcast_active();
    let pair_active = ws.core.pair_ops.state().active;
    let recording = active_id.is_some_and(|sid| ws.core.is_session_recording(sid));
    let find_open = active_id.is_some_and(|sid| ws.term_search.get(&sid).is_some_and(|s| s.open));
    let ai_open = ws.ai_panel_open;
    let modules = &ws.core.settings.modules;
    let hover_wash = tokens.hover_wash();
    let border_strong = tokens.border_strong;

    let mut left_strip = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .child(
            div()
                .id("focus-map-btn")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.5))
                .h(px(28.0))
                .px(px(11.0))
                .rounded_full()
                .bg(tokens.bg_elevated)
                .border_1()
                .border_color(tokens.border_subtle)
                .cursor_pointer()
                .flex_shrink_0()
                .hover(move |s| s.bg(hover_wash).border_color(border_strong))
                .on_click(cx.listener(|this, _ev, window, cx| {
                    this.core.set_mode(WorkspaceMode::Canvas);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(icon("network", 12.0, tokens.accent_sage))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_primary)
                        .whitespace_nowrap()
                        .child("Map ^B"),
                ),
        )
        .child(
            div()
                .w(px(1.0))
                .h(px(16.0))
                .bg(tokens.border_subtle)
                .flex_shrink_0(),
        );

    for session in sessions {
        let sid = session.id;
        let is_active = active_id == Some(sid);
        left_strip = left_strip.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .h(px(28.0))
                .pl(px(10.0))
                .pr(px(5.0))
                .gap(px(4.0))
                .rounded_full()
                .bg(if is_active {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.bg_surface, 0.45)
                })
                .border_1()
                .border_color(if is_active {
                    tokens.border_strong
                } else {
                    tokens.border_subtle
                })
                .flex_shrink_0()
                .child(
                    div()
                        .id(("term-tab", sid.as_u128() as usize))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .h_full()
                        .pr(px(4.0))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _ev, window, cx| {
                            this.core.set_active_session(sid);
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        }))
                        .child(icon(
                            "terminal",
                            12.0,
                            if is_active {
                                tokens.accent_sage
                            } else {
                                tokens.text_muted
                            },
                        ))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.0))
                                .font_weight(if is_active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(if is_active {
                                    tokens.text_primary
                                } else {
                                    tokens.text_secondary
                                })
                                .whitespace_nowrap()
                                .child(session.title),
                        ),
                )
                .child(
                    div()
                        .id(("term-tab-close", sid.as_u128() as usize))
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(18.0))
                        .h(px(18.0))
                        .rounded_full()
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_wash))
                        .on_click(cx.listener(move |this, _ev, window, cx| {
                            this.core.close_session_and_refocus(sid);
                            if this
                                .term_selection
                                .is_some_and(|(sel_sid, _, _)| sel_sid == sid)
                            {
                                this.term_selection = None;
                            }
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        }))
                        .child(icon("x", 11.0, tokens.text_muted)),
                ),
        );
    }

    left_strip = left_strip.child(
        div()
            .id("term-tab-add")
            .flex()
            .items_center()
            .justify_center()
            .w(px(28.0))
            .h(px(28.0))
            .rounded_full()
            .bg(tokens.tint(tokens.bg_surface, 0.45))
            .border_1()
            .border_color(tokens.border_subtle)
            .cursor_pointer()
            .flex_shrink_0()
            .hover(move |s| s.bg(hover_wash).border_color(border_strong))
            .on_click(cx.listener(|this, _ev, window, cx| {
                match this.core.spawn_local_shell("shell") {
                    Ok(_) => window.focus(&this.focus_handle, cx),
                    Err(err) => this.push_toast(format!("Failed to open shell: {err}")),
                }
                cx.notify();
            }))
            .child(icon("plus", 13.0, tokens.text_secondary)),
    );

    let mut splits = div()
        .flex()
        .flex_row()
        .items_center()
        .h(px(28.0))
        .px(px(3.0))
        .gap(px(2.0))
        .rounded_full()
        .bg(tokens.tint(tokens.bg_surface, 0.55))
        .border_1()
        .border_color(tokens.border_subtle)
        .child(
            div()
                .flex()
                .items_center()
                .pl(px(5.0))
                .pr(px(3.0))
                .child(icon("columns", 11.5, tokens.text_muted)),
        );

    for count in [1usize, 2, 3] {
        let active = pane_count == count;
        splits = splits.child(
            div()
                .id(("focus-layout", count))
                .flex()
                .items_center()
                .justify_center()
                .h(px(22.0))
                .px(px(7.5))
                .rounded_full()
                .bg(if active {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.text_primary, 0.0)
                })
                .border_1()
                .border_color(if active {
                    tokens.border_strong
                } else {
                    tokens.tint(tokens.border_subtle, 0.0)
                })
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if active {
                    tokens.text_primary
                } else {
                    tokens.text_muted
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    this.focus_pane_count = count;
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(format!("{count}P")),
        );
    }

    let mut controls = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .flex_shrink_0()
        .child(splits)
        .child(
            toggle_pill("focus-find-toggle", find_open, tokens.accent_sage, tokens)
                .on_click(cx.listener(|this, _ev, window, cx| {
                    if let Some(sid) = this.core.active_session_id() {
                        if this.term_search.get(&sid).is_some_and(|s| s.open) {
                            this.close_terminal_search(sid);
                        } else {
                            this.open_terminal_search(sid);
                        }
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    }
                }))
                .child(icon(
                    "search",
                    12.0,
                    if find_open {
                        tokens.accent_sage
                    } else {
                        tokens.text_secondary
                    },
                ))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if find_open {
                            tokens.accent_sage
                        } else {
                            tokens.text_secondary
                        })
                        .whitespace_nowrap()
                        .child("Find"),
                ),
        )
        .child(
            toggle_pill("focus-rec-toggle", recording, tokens.status_err, tokens)
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.toggle_active_session_recording();
                    cx.notify();
                }))
                .child(status_dot(
                    if recording {
                        tokens.status_err
                    } else {
                        tokens.text_muted
                    },
                    5.5,
                ))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .font_weight(if recording {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if recording {
                            tokens.status_err
                        } else {
                            tokens.text_secondary
                        })
                        .whitespace_nowrap()
                        .child(if recording { "REC" } else { "Record" }),
                ),
        )
        .child(
            toggle_pill(
                "broadcast-active-toggle",
                broadcast_on,
                tokens.ai_amber,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, window, cx| {
                let next = !this.core.is_broadcast_active();
                this.core.set_broadcast_active(next);
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .child(icon(
                "radio",
                12.0,
                if broadcast_on {
                    tokens.ai_amber
                } else {
                    tokens.text_secondary
                },
            ))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if broadcast_on {
                        tokens.ai_amber
                    } else {
                        tokens.text_secondary
                    })
                    .whitespace_nowrap()
                    .child(if broadcast_on {
                        "Broadcast ON"
                    } else {
                        "Broadcast"
                    }),
            ),
        );

    if modules.tunnels {
        controls = controls.child(overlay_pill(
            "focus-tunnels-btn",
            "globe",
            "Tunnels",
            false,
            OverlayKind::Tunnels,
            tokens,
            cx,
        ));
    }
    if modules.snippets {
        controls = controls.child(overlay_pill(
            "focus-snippets-btn",
            "zap",
            "Snippets",
            false,
            OverlayKind::Snippets,
            tokens,
            cx,
        ));
    }
    if modules.pair_ops {
        controls = controls.child(overlay_pill(
            "focus-pair-room",
            "users",
            if pair_active { "Pair Live" } else { "Pair" },
            pair_active,
            OverlayKind::PairOps,
            tokens,
            cx,
        ));
    }
    controls = controls.child(
        toggle_pill("focus-ai-toggle", ai_open, tokens.ai_amber, tokens)
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.ai_panel_open = !this.ai_panel_open;
                if !this.ai_panel_open {
                    this.ai_onboarding_forced = false;
                    this.ai_assistant.model_picker_open = false;
                    this.clear_ai_assistant_focus();
                }
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .child(icon(
                "cpu",
                12.0,
                if ai_open {
                    tokens.ai_amber
                } else {
                    tokens.text_secondary
                },
            ))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(if ai_open {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if ai_open {
                        tokens.ai_amber
                    } else {
                        tokens.text_secondary
                    })
                    .whitespace_nowrap()
                    .child("AI"),
            ),
    );

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .h(px(34.0))
        .gap(px(10.0))
        .flex_shrink_0()
        .child(left_strip)
        .child(controls)
        .into_any_element()
}

fn toggle_pill(
    id: &'static str,
    active: bool,
    accent: Rgba,
    tokens: &PaletteTokens,
) -> gpui::Stateful<gpui::Div> {
    let hover_wash = tokens.hover_wash();
    let border_strong = tokens.border_strong;
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .h(px(28.0))
        .px(px(9.0))
        .rounded_full()
        .bg(if active {
            tokens.tint(accent, 0.14)
        } else {
            tokens.tint(tokens.bg_surface, 0.45)
        })
        .border_1()
        .border_color(if active {
            tokens.tint(accent, 0.42)
        } else {
            tokens.border_subtle
        })
        .cursor_pointer()
        .hover(move |s| s.bg(hover_wash).border_color(border_strong))
}

fn overlay_pill(
    id: &'static str,
    icon_name: &'static str,
    label: &'static str,
    active: bool,
    overlay: OverlayKind,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let fg = if active {
        tokens.accent_sage
    } else {
        tokens.text_secondary
    };
    toggle_pill(id, active, tokens.accent_sage, tokens)
        .on_click(cx.listener(move |this, _ev, _window, cx| {
            this.toggle_overlay(overlay);
            cx.notify();
        }))
        .child(icon(icon_name, 12.0, fg))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg)
                .whitespace_nowrap()
                .child(label),
        )
        .into_any_element()
}
