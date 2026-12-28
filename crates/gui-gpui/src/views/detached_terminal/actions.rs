//! Terminal actions, clipboard/search helpers, reattachment, and context menu dispatch.

use bssh_gui_core::events::{OverlayKind, ToastLevel, WorkspaceMode};
use bssh_gui_core::settings_store::TerminalBehaviorConfig;
use bssh_gui_core::terminal::SessionManager;
use gpui::{App, ClipboardItem, Context, Pixels, Point, Window};

use super::{DetachedTerminalWindow, MAX_FONT_SIZE_PX, MIN_FONT_SIZE_PX};
use crate::components::overlays::PendingConfirmAction;
use crate::components::terminal_context_menu::{TerminalContextMenuState, TerminalMenuAction};

impl DetachedTerminalWindow {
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

    pub(super) fn has_selection(&self) -> bool {
        self.term_selection
            .is_some_and(|(sid, start, end)| sid == self.session_id && start != end)
    }

    pub(super) fn write_bytes(&self, bytes: &[u8], cx: &App) -> bool {
        if let Some(parent) = self.parent.upgrade() {
            return parent.read(cx).write_terminal_input(self.session_id, bytes);
        }
        self.sessions.write_input(self.session_id, bytes).is_ok()
    }

    pub(super) fn send_paste_text(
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

    pub(super) fn refresh_search(&mut self) {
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

    pub(super) fn step_search(&mut self, forward: bool) {
        let target_line = if forward {
            self.term_search.next_match()
        } else {
            self.term_search.prev_match()
        };
        if let Some(line) = target_line {
            self.sessions.scroll_to_line(self.session_id, line);
        }
    }

    pub(super) fn execute_pending_confirm(&mut self, cx: &mut Context<Self>) {
        let Some(action) = self.pending_confirm.take() else {
            return;
        };
        if let PendingConfirmAction::MultilinePaste { text, .. } = action {
            let behavior = self.terminal_behavior(cx);
            self.send_paste_text(&text, &behavior, cx);
        }
    }

    pub(super) fn execute_osc52_read(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
            self.sessions
                .respond_osc52_clipboard(self.session_id, &text);
            cx.notify();
        }
    }

    pub(super) fn reattach_and_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn handle_menu_action(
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
}
