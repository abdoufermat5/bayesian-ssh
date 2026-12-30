//! Split-layout selector, mode toggles, and overlay action pills for the Focus tab bar.

use bssh_gui_core::events::OverlayKind;
use gpui::{AnyElement, Context, FontWeight, Rgba, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::status_dot;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_tab_bar_controls(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_id = ws.core.active_session_id();
    let pane_count = ws.focus_pane_count.clamp(1, 3);
    let broadcast_on = ws.core.is_broadcast_active();
    let pair_active = ws.core.pair_ops.state().active;
    let recording = active_id.is_some_and(|sid| ws.core.is_session_recording(sid));
    let find_open = active_id.is_some_and(|sid| ws.term_search.get(&sid).is_some_and(|s| s.open));
    let ai_open = ws.ai_panel_open;
    let modules = &ws.core.settings.modules;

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

    let hover_wash = tokens.hover_wash();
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
                .when(!active, |el| el.hover(move |s| s.bg(hover_wash)))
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
    controls
        .child(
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
        )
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
