//! Brand island, environment switcher, inline session tabs, and Spotlight trigger.

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use bssh_gui_core::terminal::TerminalSessionSummary;
use gpui::{Context, Div, FontWeight, Rgba, Stateful, div, img, prelude::*, px};

use super::{island_divider, island_shell, reset_to_mode};
use crate::app::BsshWorkspace;
use crate::components::badges::{key_cap, status_dot};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, platform_shortcut};

/// Maximum number of active session tabs displayed inline inside `Island-Sessions`.
const MAX_VISIBLE_SESSION_TABS: usize = 4;

pub(super) fn render_island_brand(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> Div {
    island_shell(tokens)
        .gap(px(10.0))
        .flex_shrink_0()
        .child(
            div()
                .id("topbar-brand-home")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .cursor_pointer()
                .on_click(cx.listener(|this, _ev, window, cx| {
                    reset_to_mode(this, WorkspaceMode::Canvas);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(img("brand/logo.svg").size(px(26.0)).flex_shrink_0())
                .child(
                    div()
                        .text_size(px(13.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .whitespace_nowrap()
                        .child("bssh"),
                ),
        )
        .child(island_divider(tokens))
        .child(render_env_switcher(ws, tokens, cx))
}

pub(super) fn render_island_sessions(
    ws: &BsshWorkspace,
    sessions: &[TerminalSessionSummary],
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> Div {
    let active_session_id = ws.core.active_session_id();
    let live_count = sessions.len();
    let spotlight_open = matches!(ws.core.overlay, OverlayKind::Spotlight);
    let hover_wash = tokens.hover_wash();

    let mut session_strip = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .flex_1()
        .min_w_0()
        .overflow_hidden();

    if sessions.is_empty() {
        session_strip = session_strip.child(
            div()
                .id("topbar-empty-shell")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .h(px(28.0))
                .px(px(10.0))
                .rounded_full()
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(|this, _ev, window, cx| {
                    match this.core.spawn_local_shell("shell") {
                        Ok(_) => {
                            this.core.set_mode(WorkspaceMode::Canvas);
                            this.core.set_overlay(OverlayKind::None);
                            this.add_host_open = false;
                            window.focus(&this.focus_handle, cx);
                        }
                        Err(err) => this.push_toast(format!("Failed to open shell: {err}")),
                    }
                    cx.notify();
                }))
                .child(status_dot(tokens.text_muted, 5.5))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(tokens.text_muted)
                        .whitespace_nowrap()
                        .child("Open local shell"),
                ),
        );
    } else {
        for (idx, session) in sessions.iter().take(MAX_VISIBLE_SESSION_TABS).enumerate() {
            let sid = session.id;
            let is_detached = ws.is_session_detached(sid);
            let is_foreign = session.workspace != ws.core.active_workspace;
            let foreign_env = is_foreign.then(|| session.workspace.clone());
            let is_active = active_session_id == Some(sid);
            let dot_color = if is_foreign {
                tokens.ai_amber
            } else if is_detached {
                tokens.accent_steel
            } else if is_active {
                tokens.status_ok
            } else {
                tokens.accent_sage
            };
            let pqc_tag = session.pqc.short_tag();
            let badge_fg = if session.pqc.is_pq() {
                tokens.status_ok
            } else if pqc_tag == "CL" {
                tokens.ai_amber
            } else {
                tokens.text_muted
            };

            session_strip = session_strip.child(
                div()
                    .id(("topbar-session-tab", idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(28.0))
                    .px(px(10.0))
                    .min_w_0()
                    .rounded_full()
                    .bg(if is_active {
                        tokens.dock_active_bg()
                    } else {
                        tokens.tint(tokens.text_primary, 0.0)
                    })
                    .border_1()
                    .border_color(if is_active {
                        tokens.island_border()
                    } else {
                        tokens.tint(tokens.text_primary, 0.0)
                    })
                    .cursor_pointer()
                    .hover(move |s| if is_active { s } else { s.bg(hover_wash) })
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        if this.is_session_detached(sid) {
                            this.reattach_session(sid, window, cx);
                        } else {
                            this.core.set_active_session(sid);
                            if !matches!(
                                this.core.mode,
                                WorkspaceMode::Canvas | WorkspaceMode::Focus
                            ) {
                                this.core.set_mode(WorkspaceMode::Canvas);
                            }
                            window.focus(&this.focus_handle, cx);
                        }
                        this.core.set_overlay(OverlayKind::None);
                        this.add_host_open = false;
                        this.fleet_search_focused = false;
                        cx.notify();
                    }))
                    .child(status_dot(dot_color, 5.5))
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(11.0))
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
                            .max_w(px(116.0))
                            .truncate()
                            .child(session.title.clone()),
                    )
                    .when(is_detached, |el| {
                        el.child(icon("external-link", 10.5, tokens.accent_steel))
                    })
                    .when_some(foreign_env, |el, env_name| {
                        el.child(mini_tag(env_name, tokens.ai_amber, true, tokens))
                    })
                    .child(mini_tag(pqc_tag, badge_fg, false, tokens)),
            );
        }

        if live_count > MAX_VISIBLE_SESSION_TABS {
            session_strip = session_strip.child(
                div()
                    .px(px(5.0))
                    .font_family(FONT_MONO)
                    .text_size(px(10.0))
                    .text_color(tokens.text_muted)
                    .flex_shrink_0()
                    .child(format!("+{}", live_count - MAX_VISIBLE_SESSION_TABS)),
            );
        }
    }

    let search_trigger = div()
        .id("spotlight-trigger")
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .h(px(28.0))
        .px(px(10.0))
        .rounded_full()
        .bg(tokens.bg_base)
        .border_1()
        .border_color(if spotlight_open {
            tokens.accent_sage
        } else {
            tokens.border_subtle
        })
        .flex_shrink_0()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_wash))
        .on_click(cx.listener(|this, _ev, window, cx| {
            this.add_host_open = false;
            this.fleet_search_focused = false;
            this.toggle_overlay(OverlayKind::Spotlight);
            window.focus(&this.focus_handle, cx);
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(icon("search", 12.5, tokens.text_muted))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(tokens.text_muted)
                        .whitespace_nowrap()
                        .child("Jump or run..."),
                ),
        )
        .child(key_cap(platform_shortcut("⌘K", "^⇧P"), tokens));

    island_shell(tokens)
        .justify_between()
        .flex_1()
        .min_w_0()
        .max_w(px(660.0))
        .gap(px(10.0))
        .child(session_strip)
        .child(search_trigger)
}

fn render_env_switcher(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> Stateful<Div> {
    let open = ws.workspace_switcher_open;
    let hover_wash = tokens.hover_wash();
    div()
        .id("topbar-env-switcher")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(26.0))
        .px(px(8.0))
        .rounded_full()
        .bg(if open {
            tokens.dock_active_bg()
        } else {
            tokens.tint(tokens.text_primary, 0.0)
        })
        .border_1()
        .border_color(if open {
            tokens.tint(tokens.accent_sage, 0.36)
        } else {
            tokens.tint(tokens.text_primary, 0.0)
        })
        .cursor_pointer()
        .hover(move |s| s.bg(hover_wash))
        .on_click(cx.listener(|this, _ev, window, cx| {
            this.toggle_workspace_switcher();
            window.focus(&this.focus_handle, cx);
            cx.notify();
        }))
        .child(status_dot(tokens.accent_sage, 6.0))
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if open {
                    tokens.text_primary
                } else {
                    tokens.text_secondary
                })
                .max_w(px(124.0))
                .truncate()
                .child(ws.core.active_workspace.clone()),
        )
        .child(icon(
            if open { "chevron-up" } else { "chevron-down" },
            12.0,
            if open {
                tokens.accent_sage
            } else {
                tokens.text_muted
            },
        ))
}

fn mini_tag(label: impl Into<String>, fg: Rgba, bordered: bool, tokens: &PaletteTokens) -> Div {
    div()
        .px(px(4.5))
        .py(px(1.0))
        .rounded(px(4.0))
        .bg(tokens.tint(fg, if bordered { 0.16 } else { 0.14 }))
        .when(bordered, |el| {
            el.border_1().border_color(tokens.tint(fg, 0.36))
        })
        .font_family(FONT_MONO)
        .text_size(px(if bordered { 8.5 } else { 9.0 }))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .flex_shrink_0()
        .child(label.into())
}
