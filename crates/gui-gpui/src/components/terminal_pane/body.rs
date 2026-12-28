//! Terminal pane body (detached placeholder or live `TerminalElement`), search overlay wiring,
//! and floating jump-to-bottom pill.

use gpui::{
    AnyElement, App, Context, ElementId, FontWeight, MouseButton, Window, div, prelude::*, px,
};

use super::{TerminalPaneSpec, workspace_search_bar_callbacks};
use crate::app::BsshWorkspace;
use crate::components::badges::tinted_button;
use crate::components::terminal_element::{TerminalElement, TerminalRenderOptions};
use crate::components::terminal_search_bar::render_terminal_search_bar;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, shadow_island};

/// Renders the floating bottom-right "Jump to bottom" pill shown when scrolled into history.
pub(crate) fn render_jump_to_bottom_pill(
    id: impl Into<ElementId>,
    display_offset: usize,
    tokens: &PaletteTokens,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let label = if display_offset == 1 {
        "↓ 1 line".to_string()
    } else {
        format!("↓ {display_offset} lines")
    };
    let hover_wash = tokens.hover_wash();

    div()
        .id(id)
        .occlude()
        .absolute()
        .bottom(px(10.0))
        .right(px(14.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .h(px(26.0))
        .px(px(10.0))
        .rounded_full()
        .bg(tokens.dock_bg())
        .border_1()
        .border_color(tokens.dock_border())
        .shadow(shadow_island())
        .cursor_pointer()
        .hover(move |s| s.bg(hover_wash))
        .on_mouse_down(MouseButton::Left, |_ev, _w, cx| {
            cx.stop_propagation();
        })
        .on_click(move |_ev, window, cx| {
            cx.stop_propagation();
            on_click(window, cx);
        })
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tokens.accent_sage)
                .whitespace_nowrap()
                .child(label),
        )
        .into_any_element()
}

pub(super) fn render_terminal_body(
    spec: TerminalPaneSpec,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let sid = spec.session_id;
    let workspace = cx.entity();

    if spec.detached {
        return div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .h_full()
            .items_center()
            .justify_center()
            .gap(px(10.0))
            .p(px(16.0))
            .bg(tokens.bg_base)
            .child(icon("external-link", 18.0, tokens.accent_steel))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(tokens.text_secondary)
                    .child("Session open in detached popout window"),
            )
            .child(
                tinted_button(
                    format!("{}-reattach", spec.id_prefix),
                    "Reattach Here",
                    tokens.accent_sage,
                    tokens,
                )
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    this.reattach_session(sid, window, cx);
                    cx.notify();
                })),
            )
            .into_any_element();
    }

    let display_offset = spec
        .sessions
        .snapshot_grid_shared(sid, &spec.palette)
        .map(|snap| snap.display_offset)
        .unwrap_or(0);
    let search_open = spec.search.as_ref().is_some_and(|s| s.open);
    let (search_matches, active_search_match) = match spec.search.as_ref() {
        Some(s) if s.open => (
            s.matches.clone(),
            (!s.matches.is_empty()).then_some(s.active_index.min(s.matches.len() - 1)),
        ),
        _ => (Vec::new(), None),
    };
    let options = TerminalRenderOptions {
        font_family: spec.font_family,
        font_size: spec.font_size,
        line_height_ratio: spec.line_height,
        cursor_style: spec.cursor_style,
        cursor_blink: spec.cursor_blink,
        focused: spec.focused,
        allow_splits: spec.allow_splits,
        visual_bell_active: spec.visual_bell_active,
        selection: spec.selection,
        search_matches,
        active_search_match,
        hovered_link: spec.hovered_link,
    };

    let mut body = div()
        .relative()
        .flex()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .w_full()
        .h_full()
        .overflow_hidden()
        .child(TerminalElement::new(
            sid,
            spec.sessions,
            spec.palette,
            *tokens,
            options,
            workspace.clone(),
        ));

    if search_open && let Some(ref search_state) = spec.search {
        body = body.child(render_terminal_search_bar(
            search_state,
            tokens,
            workspace_search_bar_callbacks(workspace.clone(), sid),
        ));
    }

    if display_offset > 0 {
        let jump_ws = workspace;
        body = body.child(render_jump_to_bottom_pill(
            (spec.id_prefix, 12usize),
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

    body.into_any_element()
}
