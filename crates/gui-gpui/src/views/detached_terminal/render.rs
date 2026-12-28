//! `Render` implementation for the detached GPU terminal popout window.

use std::time::Instant;

use bssh_gui_core::events::PqcBadge;
use bssh_gui_core::settings_store::TerminalBehaviorConfig;
use bssh_gui_core::theme::ThemeId;
use gpui::{
    Context, FontWeight, MouseButton, MouseDownEvent, Window, WindowControlArea, div, img,
    prelude::*, px,
};

use super::DetachedTerminalWindow;
use crate::components::badges::status_dot;
use crate::components::terminal_context_menu::render_terminal_context_menu;
use crate::components::terminal_element::{TerminalElement, TerminalRenderOptions};
use crate::components::terminal_pane::render_jump_to_bottom_pill;
use crate::components::terminal_search_bar::render_terminal_search_bar;
use crate::components::window_chrome::{render_window_controls, render_window_resize_edges};
use crate::theme_bridge::{FONT_MONO, FONT_UI, PaletteTokens, icon, shadow_island};

impl Render for DetachedTerminalWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (palette, base_font_size, line_height, behavior) = self
            .parent
            .upgrade()
            .map(|p| {
                let ws = p.read(cx);
                (
                    ws.core.palette(),
                    ws.core.effects.font_size_px,
                    ws.core.effects.line_height,
                    ws.core.settings.terminal.clone(),
                )
            })
            .unwrap_or_else(|| {
                (
                    ThemeId::default().palette(),
                    13.0,
                    1.38,
                    TerminalBehaviorConfig::default(),
                )
            });
        let font_size = self.zoom_font_size.unwrap_or(base_font_size);
        let tokens = PaletteTokens::from_palette(palette);
        let viewport_size = window.viewport_size();

        let session = self
            .sessions
            .list_sessions()
            .into_iter()
            .find(|s| s.id == self.session_id);
        let selection = self
            .term_selection
            .and_then(|(sid, s, e)| (sid == self.session_id).then_some((s, e)));

        let (title, pill_label, pill_col) = match session.as_ref() {
            Some(s) => {
                let (lbl, col) = if s.host_uri.starts_with("local://") {
                    ("LOCAL PTY".to_string(), tokens.accent_sage)
                } else {
                    match &s.pqc {
                        PqcBadge::PostQuantum { .. } => {
                            ("PQ · ML-KEM-768".to_string(), tokens.status_ok)
                        }
                        PqcBadge::Classical { .. } => ("CL LEGACY".to_string(), tokens.ai_amber),
                        PqcBadge::Unknown => ("SSH".to_string(), tokens.accent_steel),
                    }
                };
                (s.title.clone(), lbl, col)
            }
            None => (
                "Session closed".to_string(),
                "EXITED".to_string(),
                tokens.text_muted,
            ),
        };

        let hover_wash = tokens.hover_wash();
        let cta_hover = tokens.tint(tokens.cta_bg, 0.88);
        let pinned = self.pinned;
        let is_zoomed = self.zoom_font_size.is_some();

        // Penpot 02.C Floating Header Pill (draggable CSD titlebar)
        let header_pill = div()
            .id("detached-header-pill")
            .window_control_area(WindowControlArea::Drag)
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .h(px(42.0))
            .px(px(12.0))
            .rounded_full()
            .bg(tokens.island_bg())
            .border_1()
            .border_color(tokens.island_border())
            .shadow(shadow_island())
            .on_mouse_down(MouseButton::Left, |ev: &MouseDownEvent, window, _cx| {
                if ev.click_count >= 2 {
                    window.zoom_window();
                } else {
                    window.start_window_move();
                }
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(9.0))
                    .min_w_0()
                    .child(img("brand/logo.svg").size(px(24.0)).flex_shrink_0())
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tokens.text_primary)
                            .truncate()
                            .child(title),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(5.0))
                            .h(px(21.0))
                            .px(px(8.0))
                            .rounded_full()
                            .bg(tokens.tint(pill_col, 0.12))
                            .border_1()
                            .border_color(tokens.tint(pill_col, 0.34))
                            .font_family(FONT_MONO)
                            .text_size(px(9.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pill_col)
                            .flex_shrink_0()
                            .child(status_dot(pill_col, 4.5))
                            .child(pill_label),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .flex_shrink_0()
                    .when(is_zoomed, |el| {
                        el.child(
                            div()
                                .id("detached-zoom-badge")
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
                                .on_click(cx.listener(|this, _ev, window, cx| {
                                    this.reset_zoom();
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                }))
                                .child(format!("{font_size:.0}px")),
                        )
                    })
                    .when(selection.is_some_and(|(s, e)| s != e), |el| {
                        el.child(
                            div()
                                .id("detached-copy-btn")
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(4.5))
                                .h(px(26.0))
                                .px(px(10.0))
                                .rounded_full()
                                .bg(tokens.tint(tokens.accent_sage, 0.14))
                                .border_1()
                                .border_color(tokens.tint(tokens.accent_sage, 0.36))
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_wash))
                                .on_mouse_down(MouseButton::Left, |_ev, _w, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(cx.listener(|this, _ev, window, cx| {
                                    let _ = this.copy_selection(cx);
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                }))
                                .child(icon("copy", 11.5, tokens.accent_sage))
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(tokens.accent_sage)
                                        .child("Copy"),
                                ),
                        )
                    })
                    .child(
                        div()
                            .id("detached-pin-btn")
                            .flex()
                            .items_center()
                            .justify_center()
                            .h(px(28.0))
                            .px(px(12.0))
                            .rounded_full()
                            .bg(if pinned {
                                tokens.tint(tokens.accent_sage, 0.16)
                            } else {
                                tokens.tint(tokens.text_primary, 0.04)
                            })
                            .border_1()
                            .border_color(if pinned {
                                tokens.tint(tokens.accent_sage, 0.42)
                            } else {
                                tokens.border_subtle
                            })
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if pinned {
                                tokens.accent_sage
                            } else {
                                tokens.text_secondary
                            })
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_wash))
                            .on_mouse_down(MouseButton::Left, |_ev, _w, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(cx.listener(|this, _ev, window, cx| {
                                this.pinned = !this.pinned;
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            }))
                            .child(if pinned { "Pinned" } else { "Pin" }),
                    )
                    .child(
                        div()
                            .id("detached-reattach-btn")
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .h(px(28.0))
                            .px(px(13.0))
                            .rounded_full()
                            .bg(tokens.cta_bg)
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tokens.cta_fg)
                            .cursor_pointer()
                            .hover(move |s| s.bg(cta_hover))
                            .on_mouse_down(MouseButton::Left, |_ev, _w, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(cx.listener(|this, _ev, window, cx| {
                                this.reattach_and_close(window, cx);
                            }))
                            .child(icon("dock-in", 12.5, tokens.cta_fg))
                            .child("Reattach"),
                    )
                    .child(render_window_controls("detached-win-ctrl", &tokens)),
            );

        let terminal_card = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .rounded(px(18.0))
            .bg(tokens.terminal_card_bg())
            .border_1()
            .border_color(tokens.card_border())
            .shadow(shadow_island())
            .overflow_hidden()
            .child(if session.is_some() {
                let display_offset = self
                    .sessions
                    .snapshot_grid_shared(self.session_id, &palette)
                    .map(|snap| snap.display_offset)
                    .unwrap_or(0);
                let visual_bell_active = self
                    .visual_bell_until
                    .is_some_and(|until| until > Instant::now());
                let (search_matches, active_search_match) = if self.term_search.open {
                    (
                        self.term_search.matches.clone(),
                        (!self.term_search.matches.is_empty()).then_some(
                            self.term_search
                                .active_index
                                .min(self.term_search.matches.len() - 1),
                        ),
                    )
                } else {
                    (Vec::new(), None)
                };
                let options = TerminalRenderOptions {
                    font_family: behavior.font_family,
                    font_size,
                    line_height_ratio: line_height,
                    cursor_style: behavior.cursor_style,
                    cursor_blink: behavior.cursor_blink,
                    focused: true,
                    allow_splits: false,
                    visual_bell_active,
                    selection,
                    search_matches,
                    active_search_match,
                    hovered_link: self.hovered_link.clone(),
                };
                let self_entity = cx.entity();

                let mut body = div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .overflow_hidden()
                    .child(TerminalElement::new(
                        self.session_id,
                        self.sessions.clone(),
                        palette,
                        tokens,
                        options,
                        self_entity.clone(),
                    ));

                if self.term_search.open {
                    let callbacks = self.search_bar_callbacks(cx);
                    body = body.child(render_terminal_search_bar(
                        &self.term_search,
                        &tokens,
                        callbacks,
                    ));
                }

                if display_offset > 0 {
                    let jump_ent = self_entity;
                    let sid = self.session_id;
                    body = body.child(render_jump_to_bottom_pill(
                        "detached-jump-bottom",
                        display_offset,
                        &tokens,
                        move |window, cx| {
                            jump_ent.update(cx, |this, cx| {
                                this.sessions.scroll_to_bottom(sid);
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            });
                        },
                    ));
                }

                body.into_any_element()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(tokens.text_secondary)
                            .child("This terminal session has ended."),
                    )
                    .child(
                        div()
                            .id("detached-ended-close-btn")
                            .flex()
                            .items_center()
                            .justify_center()
                            .h(px(30.0))
                            .px(px(14.0))
                            .rounded_full()
                            .bg(tokens.cta_bg)
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tokens.cta_fg)
                            .cursor_pointer()
                            .hover(move |s| s.bg(cta_hover))
                            .on_click(|_ev, window, _cx| {
                                window.remove_window();
                            })
                            .child("Close Window"),
                    )
                    .into_any_element()
            });

        let confirm_scrim = self.render_inline_confirm_scrim(&tokens, cx);
        let context_menu_el = self.context_menu.as_ref().map(|menu_state| {
            let action_ent = cx.entity();
            let dismiss_ent = cx.entity();
            render_terminal_context_menu(
                menu_state,
                viewport_size,
                &tokens,
                move |action, window, cx| {
                    action_ent.update(cx, |this, cx| {
                        this.context_menu = None;
                        this.handle_menu_action(action, window, cx);
                    });
                },
                move |window, cx| {
                    dismiss_ent.update(cx, |this, cx| {
                        this.context_menu = None;
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    });
                },
            )
        });

        div()
            .id("detached-window-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .p(px(14.0))
            .gap(px(12.0))
            .bg(tokens.bg_base)
            .border_1()
            .border_color(tokens.island_border())
            .font_family(FONT_UI)
            .text_color(tokens.text_primary)
            .overflow_hidden()
            .child(header_pill)
            .child(terminal_card)
            .when_some(confirm_scrim, |el, scrim| el.child(scrim))
            .when_some(context_menu_el, |el, menu| el.child(menu))
            .children(render_window_resize_edges("detached-resize"))
    }
}
