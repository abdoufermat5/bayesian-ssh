//! Native Detached GPU Terminal Popout Window (Penpot `02.C`).
//!
//! Shares the exact live `SessionManager` PTY with `BsshWorkspace` (zero reconnect or
//! buffer loss), uses client-side Penpot chrome (`WindowDecorations::Client`), and safely
//! reattaches the session back into the main workspace on `Reattach` or window close.

use std::time::Duration;

use bssh_gui_core::events::{CoreEvent, EventBus, PqcBadge, ToastLevel};
use bssh_gui_core::terminal::SessionManager;
use bssh_gui_core::theme::ThemeId;
use gpui::{
    ClipboardItem, Context, Entity, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    MouseDownEvent, Task, WeakEntity, Window, WindowControlArea, div, img, prelude::*, px,
};
use uuid::Uuid;

use crate::app::{BsshWorkspace, TermSelection, keystroke_to_terminal_bytes};
use crate::components::badges::status_dot;
use crate::components::terminal_element::TerminalElement;
use crate::components::window_chrome::{render_window_controls, render_window_resize_edges};
use crate::theme_bridge::{FONT_MONO, FONT_UI, PaletteTokens, icon, shadow_island};

/// Independent GPUI popout window hosting one detached live terminal session.
pub struct DetachedTerminalWindow {
    pub session_id: Uuid,
    pub sessions: SessionManager,
    pub parent: WeakEntity<BsshWorkspace>,
    pub focus_handle: FocusHandle,
    pub pinned: bool,
    pub term_selection: Option<TermSelection>,
    pub selecting_terminal: Option<(Uuid, (usize, usize))>,
    reattached: bool,
    _event_loop_task: Task<()>,
}

impl DetachedTerminalWindow {
    /// Creates a detached GPU popout window bound to an active `SessionManager` session.
    pub fn new(
        session_id: Uuid,
        sessions: SessionManager,
        bus: EventBus,
        parent: Entity<BsshWorkspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut rx = bus.subscribe();
        let parent_weak = parent.downgrade();
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let _event_loop_task = cx.spawn(async move |this, cx| {
            let mut last_paint = std::time::Instant::now() - Duration::from_secs(1);
            let is_relevant = |ev: CoreEvent| match ev {
                CoreEvent::SessionOutput {
                    session_id: sid, ..
                }
                | CoreEvent::CommandFinished {
                    session_id: sid, ..
                }
                | CoreEvent::SessionExited {
                    session_id: sid, ..
                } => sid == session_id,
                CoreEvent::ThemeChanged(_) => true,
                _ => false,
            };
            loop {
                let mut needs_repaint = match rx.recv().await {
                    Ok(ev) => is_relevant(ev),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => true,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                };
                if needs_repaint {
                    let elapsed = last_paint.elapsed();
                    if elapsed < Duration::from_millis(8) {
                        cx.background_executor()
                            .timer(Duration::from_millis(8) - elapsed)
                            .await;
                    }
                }
                loop {
                    match rx.try_recv() {
                        Ok(ev) => {
                            if is_relevant(ev) {
                                needs_repaint = true;
                            }
                        }
                        Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {
                            needs_repaint = true;
                        }
                        Err(tokio::sync::broadcast::error::TryRecvError::Empty) => break,
                        Err(tokio::sync::broadcast::error::TryRecvError::Closed) => return,
                    }
                }
                if needs_repaint {
                    let ok = this.update(cx, |_win, cx| cx.notify()).is_ok();
                    if !ok {
                        return;
                    }
                    last_paint = std::time::Instant::now();
                } else if this.upgrade().is_none() {
                    return;
                }
            }
        });

        // When the detached OS window closes for any reason, automatically return the session
        // back to the main workspace so the user's running SSH/shell session is never orphaned.
        let sid_on_close = session_id;
        let parent_on_close = parent_weak.clone();
        cx.on_release(move |win: &mut Self, cx| {
            if !win.reattached
                && let Some(parent_entity) = parent_on_close.upgrade()
            {
                parent_entity.update(cx, |ws, cx| {
                    ws.on_detached_window_closed(sid_on_close);
                    cx.notify();
                });
            }
        })
        .detach();

        Self {
            session_id,
            sessions,
            parent: parent_weak,
            focus_handle,
            pinned: false,
            term_selection: None,
            selecting_terminal: None,
            reattached: false,
            _event_loop_task,
        }
    }

    fn reattach_and_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reattached = true;
        let sid = self.session_id;
        if let Some(parent) = self.parent.upgrade() {
            parent.update(cx, |ws, cx| {
                ws.on_detached_window_closed(sid);
                ws.core.set_active_session(sid);
                let title = ws
                    .core
                    .sessions
                    .list_sessions()
                    .into_iter()
                    .find(|s| s.id == sid)
                    .map(|s| s.title)
                    .unwrap_or_else(|| "session".to_string());
                ws.push_toast_with_level(
                    ToastLevel::Success,
                    format!("Reattached session: {title}"),
                );
                cx.notify();
            });
        }
        window.remove_window();
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        // Copy / Paste inside detached terminal window.
        if (ks.modifiers.control && ks.modifiers.shift && ks.key.eq_ignore_ascii_case("c"))
            || (ks.modifiers.platform && ks.key.eq_ignore_ascii_case("c"))
        {
            if let Some((sid, start, end)) = self.term_selection {
                let text = self.sessions.extract_text(sid, start, end);
                if !text.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            }
            return;
        }
        if (ks.modifiers.control && ks.modifiers.shift && ks.key.eq_ignore_ascii_case("v"))
            || (ks.modifiers.platform && ks.key.eq_ignore_ascii_case("v"))
        {
            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text())
                && !text.is_empty()
            {
                self.term_selection = None;
                let _ = self.sessions.write_input(self.session_id, text.as_bytes());
                cx.notify();
            }
            return;
        }
        // Quick reattach shortcut: Ctrl+Shift+D / Cmd+Shift+D
        if (ks.modifiers.control || ks.modifiers.platform)
            && ks.modifiers.shift
            && ks.key.eq_ignore_ascii_case("d")
        {
            self.reattach_and_close(window, cx);
            return;
        }
        if ks.modifiers.platform {
            return;
        }
        if let Some(bytes) = keystroke_to_terminal_bytes(ks) {
            self.term_selection = None;
            let _ = self.sessions.write_input(self.session_id, &bytes);
            cx.notify();
        }
    }
}

impl Render for DetachedTerminalWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (palette, font_size, line_height) = self
            .parent
            .upgrade()
            .map(|p| {
                let ws = p.read(cx);
                (
                    ws.core.palette(),
                    ws.core.effects.font_size_px,
                    ws.core.effects.line_height,
                )
            })
            .unwrap_or_else(|| (ThemeId::default().palette(), 13.0, 1.38));
        let tokens = PaletteTokens::from_palette(palette);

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
                    .when_some(selection.filter(|(s, e)| s != e), |el, (start, end)| {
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
                                .on_click(cx.listener(move |this, _ev, window, cx| {
                                    let text =
                                        this.sessions.extract_text(this.session_id, start, end);
                                    if !text.is_empty() {
                                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                                    }
                                    this.term_selection = None;
                                    this.selecting_terminal = None;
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
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .child(TerminalElement::new(
                        self.session_id,
                        self.sessions.clone(),
                        palette,
                        tokens,
                        font_size,
                        line_height,
                        true,
                        selection,
                        cx.entity(),
                    ))
                    .into_any_element()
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
            .children(render_window_resize_edges("detached-resize"))
    }
}
