//! Native Detached GPU Terminal Popout Window (Penpot `02.C`).
//!
//! Shares the exact live `SessionManager` PTY with `BsshWorkspace` (zero reconnect or
//! buffer loss), uses client-side Penpot chrome (`WindowDecorations::Client`), and safely
//! reattaches the session back into the main workspace on `Reattach` or window close.
//!
//! Provides full terminal parity with the main workspace: grid-anchored selection,
//! scrollback regex/case-sensitive search, per-window zoom, visual bell, OSC 52 policy,
//! bracketed/multi-line paste confirmation, context menu with keyboard nav, and link opening.

use std::pin::pin;
use std::time::{Duration, Instant};

use bssh_gui_core::events::{
    CoreEvent, EventBus, OverlayKind, PqcBadge, ToastLevel, WorkspaceMode,
};
use bssh_gui_core::settings_store::{Osc52Policy, TerminalBehaviorConfig};
use bssh_gui_core::terminal::{GridPoint, SessionManager};
use bssh_gui_core::theme::ThemeId;
use futures_util::future::{Either, select};
use gpui::{
    AnyElement, App, ClipboardItem, Context, Entity, FocusHandle, FontWeight, KeyDownEvent,
    Keystroke, MouseButton, MouseDownEvent, Pixels, Point, Task, WeakEntity, Window,
    WindowControlArea, div, img, prelude::*, px,
};
use uuid::Uuid;

use crate::app::{BsshWorkspace, TermSelection};
use crate::components::badges::{
    ghost_button, icon_button, key_cap, section_eyebrow, status_dot, tinted_button,
};
use crate::components::overlays::PendingConfirmAction;
use crate::components::terminal_context_menu::{
    TerminalContextMenuState, TerminalMenuAction, render_terminal_context_menu,
};
use crate::components::terminal_element::{TerminalElement, TerminalRenderOptions};
use crate::components::terminal_pane::render_jump_to_bottom_pill;
use crate::components::terminal_protocol::{
    encode_keystroke, should_smart_copy, should_smart_paste,
};
use crate::components::terminal_search_bar::{
    SearchBarCallbacks, TerminalSearchState, render_terminal_search_bar,
};
use crate::components::window_chrome::{render_window_controls, render_window_resize_edges};
use crate::theme_bridge::{FONT_MONO, FONT_UI, PaletteTokens, icon, shadow_island};

const MIN_FONT_SIZE_PX: f32 = 9.0;
const MAX_FONT_SIZE_PX: f32 = 28.0;
const VISUAL_BELL_DURATION: Duration = Duration::from_millis(160);

/// Independent GPUI popout window hosting one detached live terminal session.
pub struct DetachedTerminalWindow {
    pub session_id: Uuid,
    pub sessions: SessionManager,
    pub parent: WeakEntity<BsshWorkspace>,
    pub focus_handle: FocusHandle,
    pub pinned: bool,
    pub term_selection: Option<TermSelection>,
    pub selecting_terminal: Option<(Uuid, GridPoint)>,
    pub term_search: TerminalSearchState,
    pub zoom_font_size: Option<f32>,
    pub context_menu: Option<TerminalContextMenuState>,
    pub pending_confirm: Option<PendingConfirmAction>,
    pub pending_osc52_read: bool,
    pub hovered_link: Option<String>,
    pub visual_bell_until: Option<Instant>,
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
            let mut last_paint = Instant::now() - Duration::from_secs(1);
            let mut bell_deadline: Option<Instant> = None;

            let is_relevant = |ev: &CoreEvent| match ev {
                CoreEvent::SessionOutput {
                    session_id: sid, ..
                }
                | CoreEvent::CommandFinished {
                    session_id: sid, ..
                }
                | CoreEvent::SessionExited {
                    session_id: sid, ..
                }
                | CoreEvent::TerminalClipboardWrite {
                    session_id: sid, ..
                }
                | CoreEvent::TerminalClipboardReadRequest { session_id: sid }
                | CoreEvent::TerminalTitleChanged {
                    session_id: sid, ..
                }
                | CoreEvent::TerminalBell { session_id: sid } => *sid == session_id,
                CoreEvent::ThemeChanged(_) => true,
                _ => false,
            };

            loop {
                let mut pending_events: Vec<CoreEvent> = Vec::new();
                let mut clear_expired_bell = false;

                let mut needs_repaint = if let Some(deadline) = bell_deadline {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        bell_deadline = None;
                        clear_expired_bell = true;
                        true
                    } else {
                        let recv_fut = pin!(rx.recv());
                        let timer_fut = pin!(cx.background_executor().timer(remaining));
                        match select(recv_fut, timer_fut).await {
                            Either::Left((res, _)) => match res {
                                Ok(ev) => {
                                    let rel = is_relevant(&ev);
                                    if rel {
                                        pending_events.push(ev);
                                    }
                                    rel
                                }
                                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => true,
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                            },
                            Either::Right(((), _)) => {
                                bell_deadline = None;
                                clear_expired_bell = true;
                                true
                            }
                        }
                    }
                } else {
                    match rx.recv().await {
                        Ok(ev) => {
                            let rel = is_relevant(&ev);
                            if rel {
                                pending_events.push(ev);
                            }
                            rel
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => true,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                    }
                };
                if needs_repaint && !clear_expired_bell {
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
                            if is_relevant(&ev) {
                                needs_repaint = true;
                                pending_events.push(ev);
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
                    let ok = this
                        .update(cx, |win, cx| {
                            if clear_expired_bell
                                && win
                                    .visual_bell_until
                                    .is_some_and(|until| Instant::now() >= until)
                            {
                                win.visual_bell_until = None;
                            }
                            let behavior = win.terminal_behavior(cx);
                            for ev in pending_events {
                                match ev {
                                    CoreEvent::TerminalClipboardWrite {
                                        session_id: sid,
                                        text,
                                    } if sid == session_id => {
                                        if !matches!(behavior.osc52_policy, Osc52Policy::Off) {
                                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                                        }
                                    }
                                    CoreEvent::TerminalClipboardReadRequest { session_id: sid }
                                        if sid == session_id =>
                                    {
                                        if matches!(behavior.osc52_policy, Osc52Policy::Prompt) {
                                            win.pending_osc52_read = true;
                                        }
                                    }
                                    CoreEvent::TerminalTitleChanged {
                                        session_id: sid, ..
                                    } if sid == session_id => {}
                                    CoreEvent::TerminalBell { session_id: sid }
                                        if sid == session_id && behavior.visual_bell =>
                                    {
                                        let until = Instant::now() + VISUAL_BELL_DURATION;
                                        win.visual_bell_until = Some(until);
                                        bell_deadline = Some(until);
                                    }
                                    _ => {}
                                }
                            }
                            cx.notify();
                        })
                        .is_ok();
                    if !ok {
                        return;
                    }
                    last_paint = Instant::now();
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
            term_search: TerminalSearchState::default(),
            zoom_font_size: None,
            context_menu: None,
            pending_confirm: None,
            pending_osc52_read: false,
            hovered_link: None,
            visual_bell_until: None,
            reattached: false,
            _event_loop_task,
        }
    }

    /// Returns the effective terminal behavior preferences inherited from the main workspace.
    pub fn terminal_behavior(&self, cx: &App) -> TerminalBehaviorConfig {
        self.parent
            .upgrade()
            .map(|p| p.read(cx).core.settings.terminal.clone())
            .unwrap_or_default()
    }

    /// Adjusts this detached window's font size zoom by `delta_px` (clamped to `9.0..=28.0`).
    pub fn adjust_zoom_delta(&mut self, delta_px: f32, cx: &mut Context<Self>) {
        let base_size = self
            .parent
            .upgrade()
            .map(|p| p.read(cx).core.effects.font_size_px)
            .unwrap_or(13.0);
        let current = self.zoom_font_size.unwrap_or(base_size);
        let next = (current + delta_px).clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX);
        self.zoom_font_size = Some(next);
        cx.notify();
    }

    /// Clears this detached window's per-window font size zoom override.
    pub fn reset_zoom(&mut self) {
        self.zoom_font_size = None;
    }

    /// Copies the active grid selection to the clipboard, returning `true` if text was copied.
    pub fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((sid, start, end)) = self.term_selection else {
            return false;
        };
        if start == end {
            return false;
        }
        let text = self.sessions.extract_text_grid(sid, start, end);
        if text.is_empty() {
            return false;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        if self.terminal_behavior(cx).clear_selection_on_copy {
            self.term_selection = None;
            self.selecting_terminal = None;
        }
        true
    }

    /// Pastes clipboard contents honoring multi-line confirmation, bracketed paste, and scroll-on-input.
    pub fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        let behavior = self.terminal_behavior(cx);
        if behavior.confirm_multiline_paste && text.contains('\n') {
            let line_count = text.lines().count().max(2);
            self.pending_confirm = Some(PendingConfirmAction::MultilinePaste {
                session_id: self.session_id,
                text,
                line_count,
            });
            cx.notify();
            return;
        }
        self.send_paste_text(&text, &behavior, cx);
    }

    /// Opens the floating terminal context menu at `position`.
    pub fn open_context_menu(&mut self, position: Point<Pixels>, link_url: Option<String>) {
        let mut menu = TerminalContextMenuState {
            session_id: self.session_id,
            position,
            link_url,
            has_selection: self.has_selection(),
            is_zoomed: self.zoom_font_size.is_some(),
            is_popped_out: true,
            allow_splits: false,
            selected_index: 0,
        };
        if let Some(first_enabled) = menu.entries().iter().position(|e| e.enabled) {
            menu.selected_index = first_enabled;
        }
        self.context_menu = Some(menu);
    }

    /// Dismisses the floating terminal context menu if open.
    pub fn dismiss_context_menu(&mut self) {
        self.context_menu = None;
    }

    /// Safely opens an `http(s)` or `mailto:` URL using the platform default handler.
    pub fn open_link(&mut self, url: &str, _cx: &mut Context<Self>) {
        let _ = crate::app::open_terminal_url(url);
    }

    fn has_selection(&self) -> bool {
        self.term_selection
            .is_some_and(|(sid, start, end)| sid == self.session_id && start != end)
    }

    fn write_bytes(&self, bytes: &[u8], cx: &App) -> bool {
        if let Some(parent) = self.parent.upgrade() {
            return parent.read(cx).write_terminal_input(self.session_id, bytes);
        }
        self.sessions.write_input(self.session_id, bytes).is_ok()
    }

    fn send_paste_text(
        &mut self,
        text: &str,
        behavior: &TerminalBehaviorConfig,
        cx: &mut Context<Self>,
    ) {
        let bytes = self.sessions.format_paste_bytes(
            self.session_id,
            text,
            behavior.trim_trailing_newline_on_paste,
        );
        self.term_selection = None;
        self.selecting_terminal = None;
        let _ = self.write_bytes(&bytes, cx);
        if behavior.scroll_to_bottom_on_input {
            self.sessions.scroll_to_bottom(self.session_id);
        }
        cx.notify();
    }

    fn refresh_search(&mut self) {
        let query = self.term_search.query.value.clone();
        if query.is_empty() {
            self.term_search.matches.clear();
            self.term_search.active_index = 0;
            self.term_search.invalid_regex = false;
            return;
        }
        let invalid_regex = self.term_search.use_regex
            && !SessionManager::is_valid_search_regex(&query, self.term_search.case_sensitive);
        self.term_search.invalid_regex = invalid_regex;
        if invalid_regex {
            self.term_search.matches.clear();
            self.term_search.active_index = 0;
            return;
        }
        let matches = self.sessions.search_scrollback(
            self.session_id,
            &query,
            self.term_search.case_sensitive,
            self.term_search.use_regex,
        );
        self.term_search.matches = matches;
        if self.term_search.matches.is_empty() {
            self.term_search.active_index = 0;
        } else {
            self.term_search.active_index = self
                .term_search
                .active_index
                .min(self.term_search.matches.len() - 1);
            if let Some(line) = self.term_search.active_match().map(|m| m.line) {
                self.sessions.scroll_to_line(self.session_id, line);
            }
        }
    }

    fn step_search(&mut self, forward: bool) {
        let target_line = if forward {
            self.term_search.next_match()
        } else {
            self.term_search.prev_match()
        };
        if let Some(line) = target_line {
            self.sessions.scroll_to_line(self.session_id, line);
        }
    }

    fn execute_pending_confirm(&mut self, cx: &mut Context<Self>) {
        let Some(action) = self.pending_confirm.take() else {
            return;
        };
        if let PendingConfirmAction::MultilinePaste { text, .. } = action {
            let behavior = self.terminal_behavior(cx);
            self.send_paste_text(&text, &behavior, cx);
        }
    }

    fn execute_osc52_read(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
            self.sessions
                .respond_osc52_clipboard(self.session_id, &text);
            cx.notify();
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

    fn handle_menu_action(
        &mut self,
        action: TerminalMenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            TerminalMenuAction::OpenLink(url) => self.open_link(&url, cx),
            TerminalMenuAction::CopyLink(url) => {
                cx.write_to_clipboard(ClipboardItem::new_string(url));
            }
            TerminalMenuAction::Copy => {
                let _ = self.copy_selection(cx);
            }
            TerminalMenuAction::Paste => self.paste_clipboard(cx),
            TerminalMenuAction::SelectAll => {
                if let Some((start, end)) = self.sessions.select_all_range(self.session_id) {
                    self.term_selection = Some((self.session_id, start, end));
                    self.selecting_terminal = None;
                }
            }
            TerminalMenuAction::Find => {
                self.term_search.open_and_focus();
                self.refresh_search();
            }
            TerminalMenuAction::ClearScrollback => {
                self.sessions.clear_scrollback(self.session_id);
            }
            TerminalMenuAction::ResetZoom => {
                self.reset_zoom();
            }
            TerminalMenuAction::SplitRight | TerminalMenuAction::SplitDown => {}
            TerminalMenuAction::TogglePopOut => {
                self.reattach_and_close(window, cx);
                return;
            }
            TerminalMenuAction::ExplainWithAi => {
                if let Some((_, start, end)) = self.term_selection
                    && let Some(parent) = self.parent.upgrade()
                {
                    let text = self.sessions.extract_text_grid(self.session_id, start, end);
                    if !text.trim().is_empty() {
                        parent.update(cx, |ws, cx| {
                            ws.core.set_overlay(OverlayKind::None);
                            ws.ai_intent_field
                                .set_value(format!("Explain this terminal output:\n\n{text}"));
                            ws.ai_jail_tab = 2;
                            ws.ai_intent_focused = true;
                            let ws_name = ws.core.active_workspace.clone();
                            ws.core.ai_control.refresh_for_workspace(&ws_name);
                            ws.core.set_mode(WorkspaceMode::AiJail);
                            ws.push_toast_with_level(
                                ToastLevel::Info,
                                "Selection loaded into AI Assistant",
                            );
                            cx.notify();
                        });
                    }
                }
            }
            TerminalMenuAction::SaveAsSnippet => {
                if let Some((_, start, end)) = self.term_selection
                    && let Some(parent) = self.parent.upgrade()
                {
                    let text = self.sessions.extract_text_grid(self.session_id, start, end);
                    if !text.trim().is_empty() {
                        parent.update(cx, |ws, cx| {
                            ws.editing_snippet_id = None;
                            ws.snippet_form_open = true;
                            ws.snippet_risk_index = 0;
                            ws.snippet_active_field = Some(0);
                            ws.snippet_var_focused = false;
                            ws.snippet_fields[1].set_value(text.trim().to_string());
                            ws.core.set_overlay(OverlayKind::Snippets);
                            ws.push_toast_with_level(
                                ToastLevel::Info,
                                "Selection prefilled in new Snippet",
                            );
                            cx.notify();
                        });
                    }
                }
            }
            TerminalMenuAction::BroadcastToFleet => {
                if let Some((_, start, end)) = self.term_selection
                    && let Some(parent) = self.parent.upgrade()
                {
                    let text = self.sessions.extract_text_grid(self.session_id, start, end);
                    if !text.trim().is_empty() {
                        let sid = self.session_id;
                        parent.update(cx, |ws, cx| {
                            ws.core.set_overlay(OverlayKind::None);
                            ws.batch_cmd_field.set_value(text.trim().to_string());
                            ws.batch_cmd_focused = true;
                            if ws.batch_selected_hosts.is_empty() {
                                let session_uri = ws
                                    .core
                                    .sessions
                                    .list_sessions()
                                    .into_iter()
                                    .find(|s| s.id == sid)
                                    .map(|s| s.host_uri);
                                let default_host = session_uri
                                    .as_deref()
                                    .and_then(|uri| {
                                        ws.core.fleet.iter().find(|h| h.host_uri == uri)
                                    })
                                    .or_else(|| ws.core.fleet.first())
                                    .map(|h| h.id);
                                if let Some(host_id) = default_host {
                                    ws.batch_selected_hosts.push(host_id);
                                }
                            }
                            ws.core.set_mode(WorkspaceMode::Fleet);
                            ws.push_toast_with_level(
                                ToastLevel::Info,
                                "Selection loaded into Broadcast composer (review before sending)",
                            );
                            cx.notify();
                        });
                    }
                }
            }
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;

        // 1. Context menu keyboard navigation.
        if let Some(menu) = self.context_menu.as_mut() {
            match ks.key.as_str() {
                "up" => {
                    menu.move_selection(-1);
                    cx.notify();
                }
                "down" => {
                    menu.move_selection(1);
                    cx.notify();
                }
                "enter" => {
                    let action = menu.selected_action();
                    self.context_menu = None;
                    if let Some(action) = action {
                        self.handle_menu_action(action, window, cx);
                    } else {
                        cx.notify();
                    }
                }
                "escape" => {
                    self.context_menu = None;
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                }
                _ => {}
            }
            return;
        }

        // 2. Confirmation modal routing (multi-line paste).
        if self.pending_confirm.is_some() {
            match ks.key.as_str() {
                "escape" => {
                    self.pending_confirm = None;
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                }
                "enter" => {
                    self.execute_pending_confirm(cx);
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                }
                _ => {}
            }
            return;
        }

        // 2b. OSC 52 clipboard read prompt routing.
        if self.pending_osc52_read {
            match ks.key.as_str() {
                "escape" => {
                    self.pending_osc52_read = false;
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                }
                "enter" => {
                    self.pending_osc52_read = false;
                    self.execute_osc52_read(cx);
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                }
                _ => {}
            }
            return;
        }

        // 3. Floating search bar input routing.
        if self.term_search.open && self.term_search.focused {
            match ks.key.as_str() {
                "escape" => {
                    self.term_search.close();
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                }
                "enter" => {
                    self.step_search(!ks.modifiers.shift);
                    cx.notify();
                }
                _ => {
                    let clip = is_paste_chord(ks)
                        .then(|| cx.read_from_clipboard().and_then(|c| c.text()))
                        .flatten();
                    if self.term_search.query.handle_key(ks, clip) {
                        self.refresh_search();
                        cx.notify();
                    }
                }
            }
            return;
        }

        // 4. Explicit terminal shortcuts.
        let ctrl_or_cmd = ks.modifiers.control || ks.modifiers.platform;
        if (ks.modifiers.control && ks.modifiers.shift && ks.key.eq_ignore_ascii_case("c"))
            || (ks.modifiers.platform && !ks.modifiers.shift && ks.key.eq_ignore_ascii_case("c"))
        {
            let _ = self.copy_selection(cx);
            cx.notify();
            return;
        }
        if (ks.modifiers.control && ks.modifiers.shift && ks.key.eq_ignore_ascii_case("v"))
            || (ks.modifiers.platform && !ks.modifiers.shift && ks.key.eq_ignore_ascii_case("v"))
        {
            self.paste_clipboard(cx);
            return;
        }
        if (ks.modifiers.control && ks.modifiers.shift && ks.key.eq_ignore_ascii_case("f"))
            || (ks.modifiers.platform && !ks.modifiers.shift && ks.key.eq_ignore_ascii_case("f"))
        {
            self.term_search.open_and_focus();
            self.refresh_search();
            cx.notify();
            return;
        }
        if (ks.modifiers.control && ks.modifiers.shift && ks.key.eq_ignore_ascii_case("a"))
            || (ks.modifiers.platform && !ks.modifiers.shift && ks.key.eq_ignore_ascii_case("a"))
        {
            if let Some((start, end)) = self.sessions.select_all_range(self.session_id) {
                self.term_selection = Some((self.session_id, start, end));
                self.selecting_terminal = None;
                cx.notify();
            }
            return;
        }
        if ks.modifiers.control && ks.modifiers.shift && ks.key.eq_ignore_ascii_case("k") {
            self.sessions.clear_scrollback(self.session_id);
            cx.notify();
            return;
        }
        if ctrl_or_cmd && ks.modifiers.shift && ks.key.eq_ignore_ascii_case("d") {
            self.reattach_and_close(window, cx);
            return;
        }
        if ctrl_or_cmd && !ks.modifiers.alt {
            match ks.key.as_str() {
                "=" | "+" | "equal" | "plus" => {
                    self.adjust_zoom_delta(1.0, cx);
                    return;
                }
                "-" | "minus" => {
                    self.adjust_zoom_delta(-1.0, cx);
                    return;
                }
                "0" => {
                    self.reset_zoom();
                    cx.notify();
                    return;
                }
                _ => {}
            }
        }

        // Scrollback paging shortcuts (Shift+PgUp / PgDn / Home / End).
        if ks.modifiers.shift
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && !ks.modifiers.platform
        {
            let page_rows = self
                .sessions
                .grid_dimensions(self.session_id)
                .map(|(_, rows)| rows.saturating_sub(1).max(1) as i32)
                .unwrap_or(20);
            match ks.key.as_str() {
                "pageup" => {
                    self.sessions.scroll_display(self.session_id, page_rows);
                    cx.notify();
                    return;
                }
                "pagedown" => {
                    self.sessions.scroll_display(self.session_id, -page_rows);
                    cx.notify();
                    return;
                }
                "home" => {
                    self.sessions.scroll_to_top(self.session_id);
                    cx.notify();
                    return;
                }
                "end" => {
                    self.sessions.scroll_to_bottom(self.session_id);
                    cx.notify();
                    return;
                }
                _ => {}
            }
        }

        // Smart Ctrl+C / Ctrl+V handling.
        let behavior = self.terminal_behavior(cx);
        if should_smart_copy(behavior.smart_ctrl_c_v, ks, self.has_selection()) {
            let _ = self.copy_selection(cx);
            cx.notify();
            return;
        }
        if should_smart_paste(behavior.smart_ctrl_c_v, ks) {
            self.paste_clipboard(cx);
            return;
        }

        if ks.modifiers.platform {
            return;
        }

        let app_cursor = self.sessions.mode_flags(self.session_id).app_cursor;
        if let Some(bytes) = encode_keystroke(ks, app_cursor) {
            self.term_selection = None;
            self.selecting_terminal = None;
            let _ = self.write_bytes(&bytes, cx);
            if behavior.scroll_to_bottom_on_input {
                self.sessions.scroll_to_bottom(self.session_id);
            }
            cx.notify();
        }
    }

    fn render_inline_confirm_scrim(
        &self,
        tokens: &PaletteTokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (eyebrow, title, description, confirm_label, preview_text, is_osc52) =
            if let Some(ref action) = self.pending_confirm {
                match action {
                    PendingConfirmAction::MultilinePaste {
                        text, line_count, ..
                    } => (
                        "CONFIRM MULTI-LINE PASTE",
                        format!("Paste {line_count} lines into terminal?"),
                        "Multi-line text may immediately execute commands in the active shell."
                            .to_string(),
                        "Paste Anyway",
                        Some(text.clone()),
                        false,
                    ),
                    _ => return None,
                }
            } else if self.pending_osc52_read {
                (
                    "CLIPBOARD READ REQUEST",
                    "Allow terminal program to read clipboard?".to_string(),
                    "A program running inside this terminal requested OSC 52 clipboard read access."
                        .to_string(),
                    "Allow Read",
                    None,
                    true,
                )
            } else {
                return None;
            };

        let accent = tokens.ai_amber;
        let mut body = div()
            .flex()
            .flex_col()
            .p(px(16.0))
            .gap(px(10.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens.text_primary)
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(tokens.text_secondary)
                    .child(description),
            );

        if let Some(snippet) = preview_text {
            let mut preview = div()
                .id("detached-confirm-paste-preview")
                .flex()
                .flex_col()
                .max_h(px(180.0))
                .p(px(10.0))
                .gap(px(2.0))
                .rounded(px(8.0))
                .bg(tokens.bg_base)
                .border_1()
                .border_color(tokens.border_subtle)
                .overflow_y_scroll();
            for line in snippet.lines().take(40) {
                preview = preview.child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(tokens.text_secondary)
                        .truncate()
                        .child(if line.is_empty() {
                            " ".to_string()
                        } else {
                            line.to_string()
                        }),
                );
            }
            body = body.child(preview);
        }

        let card = div()
            .id("detached-confirm-card")
            .w(px(440.0))
            .max_w(px(440.0))
            .flex()
            .flex_col()
            .rounded(px(14.0))
            .bg(tokens.dock_bg())
            .border_1()
            .border_color(tokens.dock_border())
            .shadow(shadow_island())
            .overflow_hidden()
            .on_click(|_ev, _w, cx| {
                cx.stop_propagation();
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(16.0))
                    .py(px(12.0))
                    .border_b_1()
                    .border_color(tokens.border_subtle)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(icon("alert", 14.0, accent))
                            .child(section_eyebrow(eyebrow, tokens)),
                    )
                    .child(
                        icon_button("detached-confirm-close", "x", tokens.text_secondary, tokens)
                            .on_click(cx.listener(move |this, _ev, window, cx| {
                                if is_osc52 {
                                    this.pending_osc52_read = false;
                                } else {
                                    this.pending_confirm = None;
                                }
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(body)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(16.0))
                    .py(px(12.0))
                    .border_t_1()
                    .border_color(tokens.border_subtle)
                    .bg(tokens.bg_surface)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(key_cap("Esc", tokens))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(tokens.text_muted)
                                    .child("cancel"),
                            )
                            .child(key_cap("Enter", tokens))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(tokens.text_muted)
                                    .child("confirm"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                ghost_button(
                                    "detached-confirm-cancel",
                                    "Cancel",
                                    tokens.text_secondary,
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    move |this, _ev, window, cx| {
                                        if is_osc52 {
                                            this.pending_osc52_read = false;
                                        } else {
                                            this.pending_confirm = None;
                                        }
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                tinted_button(
                                    "detached-confirm-accept",
                                    confirm_label,
                                    accent,
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    move |this, _ev, window, cx| {
                                        if is_osc52 {
                                            this.pending_osc52_read = false;
                                            this.execute_osc52_read(cx);
                                        } else {
                                            this.execute_pending_confirm(cx);
                                        }
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            );

        Some(
            div()
                .id("detached-confirm-scrim")
                .occlude()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(tokens.scrim())
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    if is_osc52 {
                        this.pending_osc52_read = false;
                    } else {
                        this.pending_confirm = None;
                    }
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(card)
                .into_any_element(),
        )
    }

    fn search_bar_callbacks(&self, cx: &mut Context<Self>) -> SearchBarCallbacks {
        let entity = cx.entity();
        let on_focus_ent = entity.clone();
        let on_case_ent = entity.clone();
        let on_regex_ent = entity.clone();
        let on_prev_ent = entity.clone();
        let on_next_ent = entity.clone();
        let on_close_ent = entity;

        SearchBarCallbacks {
            on_focus: Box::new(move |window, cx| {
                on_focus_ent.update(cx, |this, cx| {
                    this.term_search.open_and_focus();
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                });
            }),
            on_toggle_case: Box::new(move |window, cx| {
                on_case_ent.update(cx, |this, cx| {
                    this.term_search.case_sensitive = !this.term_search.case_sensitive;
                    this.refresh_search();
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                });
            }),
            on_toggle_regex: Box::new(move |window, cx| {
                on_regex_ent.update(cx, |this, cx| {
                    this.term_search.use_regex = !this.term_search.use_regex;
                    this.refresh_search();
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                });
            }),
            on_prev: Box::new(move |window, cx| {
                on_prev_ent.update(cx, |this, cx| {
                    this.step_search(false);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                });
            }),
            on_next: Box::new(move |window, cx| {
                on_next_ent.update(cx, |this, cx| {
                    this.step_search(true);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                });
            }),
            on_close: Box::new(move |window, cx| {
                on_close_ent.update(cx, |this, cx| {
                    this.term_search.close();
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                });
            }),
        }
    }
}

fn is_paste_chord(ks: &Keystroke) -> bool {
    (ks.modifiers.control || ks.modifiers.platform)
        && !ks.modifiers.alt
        && ks.key.eq_ignore_ascii_case("v")
}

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
