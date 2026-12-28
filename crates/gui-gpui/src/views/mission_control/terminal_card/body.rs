//! Living Terminal viewport body and bottom SFTP shortcut strip.

use std::time::Instant;

use bssh_gui_core::events::WorkspaceMode;
use bssh_gui_core::terminal::{GridPoint, TerminalSessionSummary};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::primary_cta_button;
use crate::components::terminal_element::{TerminalElement, TerminalRenderOptions};
use crate::components::terminal_pane::{
    render_jump_to_bottom_pill, workspace_search_bar_callbacks,
};
use crate::components::terminal_search_bar::render_terminal_search_bar;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_terminal_body(
    ws: &BsshWorkspace,
    active_session: Option<TerminalSessionSummary>,
    selection: Option<(GridPoint, GridPoint)>,
    active_detached: bool,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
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
    body.into_any_element()
}

pub(super) fn render_sftp_strip(
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let hover_wash = tokens.hover_wash();
    let border_strong = tokens.border_strong;

    div()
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
        )
        .into_any_element()
}
