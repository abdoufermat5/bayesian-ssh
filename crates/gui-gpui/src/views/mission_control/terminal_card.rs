//! Right-column `Card-LivingTerminal` housing the header, GPU terminal, banners, and SFTP strip.

use std::time::Instant;

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use bssh_gui_core::osc::ProgressState;
use gpui::{AnyElement, Context, FontWeight, MouseButton, div, prelude::*, px, relative};

use super::helpers::{
    compact_status_pill, header_action_pill, session_crypto_pill, strip_uri_scheme,
};
use super::terminal_banners::{
    render_ai_handoff_banner, render_live_approval_banner, render_local_proposal_banner,
};
use crate::app::BsshWorkspace;
use crate::components::badges::{primary_cta_button, status_dot};
use crate::components::terminal_element::{TerminalElement, TerminalRenderOptions};
use crate::components::terminal_pane::{
    render_jump_to_bottom_pill, workspace_search_bar_callbacks,
};
use crate::components::terminal_search_bar::render_terminal_search_bar;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, shadow_island};

pub(super) fn render_living_terminal_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_session = ws.active_session();
    let selection = active_session.as_ref().and_then(|session| {
        ws.term_selection
            .and_then(|(sid, start, end)| (sid == session.id).then_some((start, end)))
    });
    let tunnel_count = ws.core.tunnels.len();
    let hover_wash = tokens.hover_wash();
    let border_strong = tokens.border_strong;

    let (session_title, session_cwd, session_pill_label, session_pill_color) =
        match active_session.as_ref() {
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

    if let Some(session) = active_session.as_ref()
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

    if let (Some(session), Some((start, end))) = (active_session.as_ref(), selection)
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

    let active_detached = active_session
        .as_ref()
        .is_some_and(|s| ws.is_session_detached(s.id));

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
        .when_some(active_session.as_ref(), |el, session| {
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
        .as_ref()
        .filter(|s| s.workspace != ws.core.active_workspace)
        .map(|s| s.workspace.clone());

    let header = div()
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
        .child(header_actions);

    let mut card = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .rounded(px(22.0))
        .bg(tokens.terminal_card_bg())
        .border_1()
        .border_color(tokens.card_border())
        .shadow(shadow_island())
        .overflow_hidden()
        .child(header);

    // Optional 2px OSC 9;4 progress bar immediately under Living Terminal header
    if let Some(ref session) = active_session
        && !matches!(session.progress.state, ProgressState::Hidden)
    {
        let prog_color = match session.progress.state {
            ProgressState::Error => tokens.status_err,
            ProgressState::Paused => tokens.ai_amber,
            ProgressState::Indeterminate => tokens.accent_steel,
            _ => tokens.accent_sage,
        };
        let frac = (session.progress.percent.unwrap_or(50).clamp(0, 100) as f32 / 100.0).max(0.06);
        card = card.child(
            div()
                .w_full()
                .h(px(2.0))
                .bg(tokens.tint(tokens.text_primary, 0.06))
                .flex_shrink_0()
                .child(div().h_full().w(relative(frac)).bg(prog_color)),
        );
    }

    // Body: direct GPU TerminalElement (or detached popout indicator with 1-click Reattach)
    let body = if let Some(session) = active_session {
        if active_detached {
            let sid = session.id;
            let title = session.title.clone();
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .w_full()
                .items_center()
                .justify_center()
                .gap(px(12.0))
                .p(px(24.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(44.0))
                        .h(px(44.0))
                        .rounded(px(12.0))
                        .bg(tokens.tint(tokens.accent_steel, 0.14))
                        .border_1()
                        .border_color(tokens.tint(tokens.accent_steel, 0.36))
                        .child(icon("external-link", 20.0, tokens.accent_steel)),
                )
                .child(
                    div()
                        .text_size(px(13.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child(format!("'{title}' is open in a detached window")),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(tokens.text_secondary)
                        .child(
                            "The live PTY stays active in its popout window. Click below to bring it back here.",
                        ),
                )
                .child(
                    primary_cta_button("mc-reattach-here-btn", "Reattach Here", tokens).on_click(
                        cx.listener(move |this, _ev, window, cx| {
                            this.reattach_session(sid, window, cx);
                            cx.notify();
                        }),
                    ),
                )
        } else {
            let sid = session.id;
            let palette = ws.core.palette();
            let term_prefs = &ws.core.settings.terminal;
            let search = ws.term_search.get(&sid).cloned();
            let search_open = search.as_ref().is_some_and(|s| s.open);
            let (search_matches, active_search_match) = match search.as_ref() {
                Some(s) if s.open => (
                    s.matches.clone(),
                    (!s.matches.is_empty()).then_some(s.active_index.min(s.matches.len() - 1)),
                ),
                _ => (Vec::new(), None),
            };
            let hovered_link = ws
                .hovered_link
                .as_ref()
                .filter(|(link_sid, _)| *link_sid == sid)
                .map(|(_, url)| url.clone());
            let visual_bell_active = ws
                .visual_bell_until
                .get(&sid)
                .is_some_and(|until| *until > Instant::now());
            let display_offset = ws
                .core
                .sessions
                .snapshot_grid_shared(sid, &palette)
                .map(|snap| snap.display_offset)
                .unwrap_or(0);
            let workspace = cx.entity();
            let options = TerminalRenderOptions {
                font_family: term_prefs.font_family.clone(),
                font_size: ws.effective_font_size(sid),
                line_height_ratio: ws.core.effects.line_height,
                cursor_style: term_prefs.cursor_style,
                cursor_blink: term_prefs.cursor_blink,
                focused: true,
                allow_splits: false,
                visual_bell_active,
                selection,
                search_matches,
                active_search_match,
                hovered_link,
            };

            let mut term_wrap = div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .w_full()
                .overflow_hidden()
                .child(TerminalElement::new(
                    sid,
                    ws.core.sessions.clone(),
                    palette,
                    *tokens,
                    options,
                    workspace.clone(),
                ));

            if search_open && let Some(ref search_state) = search {
                term_wrap = term_wrap.child(render_terminal_search_bar(
                    search_state,
                    tokens,
                    workspace_search_bar_callbacks(workspace.clone(), sid),
                ));
            }

            if display_offset > 0 {
                let jump_ws = workspace;
                term_wrap = term_wrap.child(render_jump_to_bottom_pill(
                    "mc-term-jump-bottom",
                    display_offset,
                    tokens,
                    move |window, cx| {
                        jump_ws.update(cx, |this, cx| {
                            this.core.sessions.scroll_to_bottom(sid);
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        });
                    },
                ));
            }

            term_wrap
        }
    } else {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .items_center()
            .justify_center()
            .gap(px(12.0))
            .p(px(24.0))
            .child(icon("terminal", 24.0, tokens.text_muted))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens.text_primary)
                    .child("No active terminal session"),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(tokens.text_secondary)
                    .child(
                        "Launch a local shell or click any topology node on the left to connect.",
                    ),
            )
            .child(
                primary_cta_button("mc-empty-open-shell", "Open Local Shell", tokens).on_click(
                    cx.listener(|this, _ev, window, cx| {
                        match this.core.spawn_local_shell_in_place("shell") {
                            Ok(_) => {
                                window.focus(&this.focus_handle, cx);
                            }
                            Err(err) => {
                                this.push_toast(format!("Failed to open shell: {err}"));
                            }
                        }
                        cx.notify();
                    }),
                ),
            )
    };
    card = card.child(body);

    // Optional inline Cockpit-Amber AI Jail proposal gate (real MCP control-socket approvals first,
    // with fallback to any local queued proposal).
    let live_snapshot = ws.core.ai_control.snapshot();
    if let Some(approval) = live_snapshot.approvals.first().cloned() {
        card = card.child(render_live_approval_banner(approval, tokens, cx));
    } else if let Some((proposal_idx, proposal)) = ws
        .core
        .ai_proposals
        .iter()
        .enumerate()
        .find(|(_, p)| p.approved.is_none())
    {
        card = card.child(render_local_proposal_banner(
            proposal_idx,
            proposal,
            tokens,
            cx,
        ));
    }

    if let Some(handoff) = live_snapshot.handoffs.first().cloned() {
        card = card.child(render_ai_handoff_banner(handoff, tokens, cx));
    }

    // Subtle bottom SFTP drop / telemetry strip
    let sftp_strip = div()
        .id("mc-sftp-strip")
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .h(px(34.0))
        .mx(px(14.0))
        .mb(px(12.0))
        .px(px(12.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(tokens.border_subtle)
        .bg(tokens.tint(tokens.bg_surface, 0.35))
        .cursor_pointer()
        .flex_shrink_0()
        .hover(move |s| s.bg(hover_wash).border_color(border_strong))
        .on_click(cx.listener(|this, _ev, _window, cx| {
            this.core.set_mode(WorkspaceMode::Files);
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(7.0))
                .min_w_0()
                .child(icon("upload", 12.0, tokens.text_muted))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(tokens.text_secondary)
                        .truncate()
                        .child("Open Files (SFTP) to transfer files directly"),
                ),
        )
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(10.0))
                .text_color(tokens.text_muted)
                .whitespace_nowrap()
                .flex_shrink_0()
                .child("GPU · OSC 133"),
        );

    card.child(sftp_strip).into_any_element()
}
