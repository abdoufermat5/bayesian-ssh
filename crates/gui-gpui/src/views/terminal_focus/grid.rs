//! Asymmetric 1P/2P/3P resizable GPU terminal pane grid for Focus view.

use bssh_gui_core::events::OverlayKind;
use bssh_gui_core::terminal::TerminalSessionSummary;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px, relative};

use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, primary_cta_button, tinted_button};
use crate::components::resize_handle::{ResizeTarget, col_resize_handle, row_resize_handle};
use crate::components::terminal_pane::{TerminalPaneSpec, render_terminal_pane};
use crate::theme_bridge::{
    FONT_MONO, PaletteTokens, icon, platform_shortcut, shadow_card, shadow_island,
};

pub(super) fn render_pane_grid(
    ws: &BsshWorkspace,
    all_sessions: &[TerminalSessionSummary],
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_id = ws.core.active_session_id();
    let count = ws.focus_pane_count.clamp(1, 3);
    let prefixes = ["focus-p1", "focus-p2", "focus-p3"];

    // Always place the currently active session in pane 0 so newly spawned shells or clicked tabs
    // are immediately visible and focused.
    let mut visible: Vec<TerminalSessionSummary> = Vec::with_capacity(count);
    if let Some(aid) = active_id
        && let Some(active_session) = all_sessions.iter().find(|s| s.id == aid)
    {
        visible.push(active_session.clone());
    }
    for s in all_sessions {
        if visible.len() >= count {
            break;
        }
        if !visible.iter().any(|v| v.id == s.id) {
            visible.push(s.clone());
        }
    }

    let mut iter = visible.into_iter();
    let Some(primary) = iter.next() else {
        return div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .items_center()
            .justify_center()
            .rounded(px(20.0))
            .bg(tokens.terminal_card_bg())
            .border_1()
            .border_color(tokens.card_border())
            .shadow(shadow_island())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(12.0))
                    .child(icon("terminal", 24.0, tokens.text_muted))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(tokens.text_secondary)
                            .child("No open terminal sessions"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                primary_cta_button("empty-open-shell", "New Local Shell", tokens)
                                    .on_click(cx.listener(|this, _ev, window, cx| {
                                        let _ = this.core.spawn_local_shell("shell");
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                ghost_button(
                                    "empty-open-spotlight",
                                    platform_shortcut("Connect Host (⌘K)", "Connect Host (^⇧P)"),
                                    tokens.text_secondary,
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    |this, _ev, window, cx| {
                                        this.toggle_overlay(OverlayKind::Spotlight);
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            )
            .into_any_element();
    };

    let pane1 = iter.next();
    let pane2 = iter.next();

    match count {
        1 => render_framed_pane(prefixes[0], primary, true, true, ws, tokens, cx),
        2 => {
            let left_pane = render_framed_pane(prefixes[0], primary, true, false, ws, tokens, cx);
            let right_pane = match pane1 {
                Some(sec) => render_framed_pane(prefixes[1], sec, false, false, ws, tokens, cx),
                None => render_empty_split_slot(1, tokens, cx),
            };

            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .w_full()
                .child(
                    div()
                        .w(relative(ws.splits.focus_2p_ratio))
                        .h_full()
                        .min_w(px(200.0))
                        .min_h_0()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .child(left_pane),
                )
                .child(col_resize_handle(
                    "focus-2p-col-resize",
                    ResizeTarget::FocusTwoPaneCol,
                    ws,
                    tokens,
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .h_full()
                        .min_w(px(200.0))
                        .min_h_0()
                        .child(right_pane),
                )
                .into_any_element()
        }
        _ => {
            // Penpot 02.B asymmetric 3-pane split with resizable column & right-stack handles:
            // Left primary pane (default 56%); Right column stacked top/bottom (default 50/50).
            let left_pane = render_framed_pane(prefixes[0], primary, true, false, ws, tokens, cx);
            let top_right = match pane1 {
                Some(sec) => render_framed_pane(prefixes[1], sec, false, false, ws, tokens, cx),
                None => render_empty_split_slot(1, tokens, cx),
            };
            let bottom_right = match pane2 {
                Some(ter) => render_framed_pane(prefixes[2], ter, false, false, ws, tokens, cx),
                None => render_empty_split_slot(2, tokens, cx),
            };

            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .w_full()
                .child(
                    div()
                        .w(relative(ws.splits.focus_3p_col_ratio))
                        .h_full()
                        .min_w(px(220.0))
                        .min_h_0()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .child(left_pane),
                )
                .child(col_resize_handle(
                    "focus-3p-col-resize",
                    ResizeTarget::FocusThreePaneCol,
                    ws,
                    tokens,
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .h_full()
                        .min_w(px(220.0))
                        .min_h_0()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .h(relative(ws.splits.focus_3p_row_ratio))
                                .min_h(px(140.0))
                                .flex_shrink_0()
                                .child(top_right),
                        )
                        .child(row_resize_handle(
                            "focus-3p-row-resize",
                            ResizeTarget::FocusThreePaneRightRow,
                            ws,
                            tokens,
                            cx,
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_h(px(140.0))
                                .child(bottom_right),
                        ),
                )
                .into_any_element()
        }
    }
}

fn render_framed_pane(
    id_prefix: &'static str,
    session: TerminalSessionSummary,
    is_primary: bool,
    single_pane: bool,
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let sid = session.id;
    let focused = ws
        .core
        .active_session_id()
        .map_or(is_primary, |aid| aid == sid);
    let selection = ws
        .term_selection
        .filter(|(sel_sid, _, _)| *sel_sid == sid)
        .map(|(_, start, end)| (start, end));
    let term_prefs = &ws.core.settings.terminal;
    let font_size = ws.effective_font_size(sid);
    let is_zoomed = ws.term_zoom.contains_key(&sid);
    let visual_bell_active = ws
        .visual_bell_until
        .get(&sid)
        .is_some_and(|until| *until > std::time::Instant::now());
    let search = ws.term_search.get(&sid).cloned();
    let hovered_link = ws
        .hovered_link
        .as_ref()
        .filter(|(link_sid, _)| *link_sid == sid)
        .map(|(_, url)| url.clone());

    div()
        .flex()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .w_full()
        .h_full()
        .rounded(px(20.0))
        .overflow_hidden()
        .shadow(if single_pane {
            shadow_island()
        } else {
            shadow_card()
        })
        .child(render_terminal_pane(
            TerminalPaneSpec {
                id_prefix,
                session_id: sid,
                title: session.title,
                route: session.host_uri,
                pqc: session.pqc,
                font_family: term_prefs.font_family.clone(),
                font_size,
                line_height: ws.core.effects.line_height,
                cursor_style: term_prefs.cursor_style,
                cursor_blink: term_prefs.cursor_blink,
                focused,
                detached: ws.is_session_detached(sid),
                allow_splits: true,
                is_zoomed,
                visual_bell_active,
                foreign_workspace: (session.workspace != ws.core.active_workspace)
                    .then_some(session.workspace),
                sessions: ws.core.sessions.clone(),
                palette: ws.core.palette(),
                selection,
                search,
                hovered_link,
                progress: Some(session.progress),
                last_command: session.last_error_block,
            },
            tokens,
            cx,
        ))
        .into_any_element()
}

fn render_empty_split_slot(
    slot_idx: usize,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .w_full()
        .h_full()
        .items_center()
        .justify_center()
        .gap(px(10.0))
        .rounded(px(20.0))
        .bg(tokens.card_bg())
        .border_1()
        .border_color(tokens.card_border())
        .shadow(shadow_card())
        .child(icon("terminal", 18.0, tokens.text_muted))
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(11.0))
                .text_color(tokens.text_secondary)
                .child(format!("Split Pane {}", slot_idx + 1)),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    tinted_button(
                        ("focus-slot-shell", slot_idx),
                        "+ Local Shell",
                        tokens.accent_sage,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, window, cx| {
                        match this.core.spawn_local_shell("shell") {
                            Ok(_) => window.focus(&this.focus_handle, cx),
                            Err(err) => this.push_toast(format!("Failed to open shell: {err}")),
                        }
                        cx.notify();
                    })),
                )
                .child(
                    ghost_button(
                        ("focus-slot-connect", slot_idx),
                        "Connect (^K)",
                        tokens.text_secondary,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, window, cx| {
                        this.toggle_overlay(OverlayKind::Spotlight);
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    })),
                ),
        )
        .into_any_element()
}
