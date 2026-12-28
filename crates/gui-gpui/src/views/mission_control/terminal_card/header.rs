//! Living Terminal header bar with session metadata and action pills.

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use bssh_gui_core::terminal::{GridPoint, TerminalSessionSummary};
use gpui::{AnyElement, Context, FontWeight, MouseButton, div, prelude::*, px};

use super::super::helpers::{
    compact_status_pill, header_action_pill, session_crypto_pill, strip_uri_scheme,
};
use crate::app::BsshWorkspace;
use crate::components::badges::status_dot;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_terminal_header(
    ws: &BsshWorkspace,
    active_session: Option<&TerminalSessionSummary>,
    selection: Option<(GridPoint, GridPoint)>,
    active_detached: bool,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let tunnel_count = ws.core.tunnels.len();
    let hover_wash = tokens.hover_wash();

    let (session_title, session_cwd, session_pill_label, session_pill_color) = match active_session
    {
        Some(session) => {
            let cwd_display = session
                .cwd
                .clone()
                .unwrap_or_else(|| strip_uri_scheme(&session.host_uri));
            let (pill_label, pill_col) = session_crypto_pill(session, tokens);
            (
                session.title.clone(),
                Some(cwd_display),
                pill_label,
                pill_col,
            )
        }
        None => (
            "Living Terminal".to_string(),
            None,
            "IDLE".to_string(),
            tokens.text_muted,
        ),
    };

    let mut header_actions = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0();

    if let Some(session) = active_session
        && ws.term_zoom.contains_key(&session.id)
    {
        let sid = session.id;
        let zoom_label = format!("{:.0}px", ws.effective_font_size(sid));
        header_actions = header_actions.child(
            div()
                .id("mc-term-zoom-badge")
                .flex()
                .items_center()
                .justify_center()
                .h(px(26.0))
                .px(px(9.0))
                .rounded_full()
                .bg(tokens.tint(tokens.accent_sage, 0.12))
                .border_1()
                .border_color(tokens.tint(tokens.accent_sage, 0.30))
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tokens.accent_sage)
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_mouse_down(MouseButton::Left, |_ev, _w, cx| {
                    cx.stop_propagation();
                })
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    this.reset_session_zoom(sid);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(zoom_label),
        );
    }

    if let (Some(session), Some((start, end))) = (active_session, selection)
        && start != end
    {
        let sid = session.id;
        header_actions = header_actions.child(
            div()
                .id("mc-term-copy-btn")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.5))
                .h(px(26.0))
                .px(px(9.0))
                .rounded_full()
                .bg(tokens.tint(tokens.accent_sage, 0.14))
                .border_1()
                .border_color(tokens.tint(tokens.accent_sage, 0.36))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_mouse_down(MouseButton::Left, |_ev, _w, cx| {
                    cx.stop_propagation();
                })
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    let _ = this.copy_terminal_selection(sid, cx);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(icon("copy", 11.5, tokens.accent_sage))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.accent_sage)
                        .whitespace_nowrap()
                        .child("Copy"),
                ),
        );
    }

    header_actions = header_actions
        .child(
            header_action_pill(
                "mc-term-split-btn",
                "columns",
                "Split",
                tokens.text_primary,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.focus_pane_count = 2;
                this.core.set_mode(WorkspaceMode::Focus);
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        )
        .when_some(active_session, |el, session| {
            let sid = session.id;
            el.child(
                header_action_pill(
                    "mc-term-popout-btn",
                    if active_detached {
                        "dock-in"
                    } else {
                        "external-link"
                    },
                    if active_detached {
                        "Reattach"
                    } else {
                        "Popout"
                    },
                    if active_detached {
                        tokens.accent_sage
                    } else {
                        tokens.text_primary
                    },
                    tokens,
                )
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    if this.is_session_detached(sid) {
                        this.reattach_session(sid, window, cx);
                    } else {
                        this.detach_session(sid, cx);
                    }
                    cx.notify();
                })),
            )
        })
        .child(
            header_action_pill(
                "mc-term-new-shell-btn",
                "plus",
                "Shell",
                tokens.text_primary,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, window, cx| {
                match this.core.spawn_local_shell_in_place("shell") {
                    Ok(_) => {
                        window.focus(&this.focus_handle, cx);
                    }
                    Err(err) => {
                        this.push_toast(format!("Failed to open shell: {err}"));
                    }
                }
                cx.notify();
            })),
        )
        .child(
            header_action_pill(
                "mc-term-tunnels-btn",
                "zap",
                format!("Tunnels ({tunnel_count})"),
                tokens.accent_sage,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, _window, cx| {
                this.toggle_overlay(OverlayKind::Tunnels);
                cx.notify();
            })),
        )
        .child(
            header_action_pill(
                "mc-term-snippets-btn",
                "terminal",
                "Snippets",
                tokens.text_secondary,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, _window, cx| {
                this.toggle_overlay(OverlayKind::Snippets);
                cx.notify();
            })),
        );

    let foreign_env = active_session
        .filter(|s| s.workspace != ws.core.active_workspace)
        .map(|s| s.workspace.clone());

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .h(px(46.0))
        .px(px(16.0))
        .border_b_1()
        .border_color(tokens.border_subtle)
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .flex_1()
                .child(status_dot(
                    if foreign_env.is_some() {
                        tokens.ai_amber
                    } else if active_session.is_some() {
                        tokens.accent_sage
                    } else {
                        tokens.text_muted
                    },
                    7.0,
                ))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .whitespace_nowrap()
                        .child(session_title),
                )
                .when_some(foreign_env, |el, env_name| {
                    el.child(compact_status_pill(
                        format!("ENV: {env_name}"),
                        tokens.ai_amber,
                        tokens,
                    ))
                })
                .when_some(session_cwd, |el, cwd| {
                    el.child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(11.0))
                            .text_color(tokens.text_muted)
                            .truncate()
                            .child(cwd),
                    )
                })
                .child(compact_status_pill(
                    session_pill_label,
                    session_pill_color,
                    tokens,
                )),
        )
        .child(header_actions)
        .into_any_element()
}
