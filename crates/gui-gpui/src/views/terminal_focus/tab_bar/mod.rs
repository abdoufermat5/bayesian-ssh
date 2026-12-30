//! Inline 34px session tab strip, split-layout selector, and mode toggles for Focus view.

mod actions;

use bssh_gui_core::events::WorkspaceMode;
use bssh_gui_core::terminal::TerminalSessionSummary;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, platform_shortcut};

use actions::render_tab_bar_controls;

pub(in crate::views::terminal_focus) fn render_session_tab_bar(
    ws: &BsshWorkspace,
    sessions: &[TerminalSessionSummary],
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_id = ws.core.active_session_id();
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
                        .child(platform_shortcut("Map ⌘B", "Map ^⇧B")),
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
                                .child(session.title.clone()),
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
                            crate::components::terminal_element::evict_terminal_row_cache(sid);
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

    let controls = render_tab_bar_controls(ws, tokens, cx);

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
