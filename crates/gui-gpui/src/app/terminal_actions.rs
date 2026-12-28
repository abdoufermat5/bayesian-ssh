//! Terminal-scoped workspace actions: zoom, clipboard copy/paste, scrollback,
//! search bar orchestration, hyperlink opening, and context menu execution.

use std::process::{Command, Stdio};

use bssh_gui_core::events::{OverlayKind, ToastLevel, WorkspaceMode};
use bssh_gui_core::terminal::SessionManager;
use gpui::{ClipboardItem, Context, Pixels, Point, Window};
use uuid::Uuid;

use super::BsshWorkspace;
use super::helpers::default_snippet_fields;
use crate::components::overlays::PendingConfirmAction;
use crate::components::terminal_context_menu::{TerminalContextMenuState, TerminalMenuAction};

const MIN_TERMINAL_FONT_PX: f32 = 9.0;
const MAX_TERMINAL_FONT_PX: f32 = 32.0;

impl BsshWorkspace {
    /// Returns the effective font size (in px) for a terminal session, applying any per-session zoom.
    #[must_use]
    pub fn effective_font_size(&self, session_id: Uuid) -> f32 {
        self.term_zoom
            .get(&session_id)
            .copied()
            .unwrap_or(self.core.effects.font_size_px)
            .clamp(MIN_TERMINAL_FONT_PX, MAX_TERMINAL_FONT_PX)
    }

    /// Adjusts a terminal session's zoom level by `delta_px`, clamped to `9.0..=32.0`.
    pub fn adjust_session_zoom(&mut self, session_id: Uuid, delta_px: f32) {
        let base = self
            .core
            .effects
            .font_size_px
            .clamp(MIN_TERMINAL_FONT_PX, MAX_TERMINAL_FONT_PX);
        let next = (self.effective_font_size(session_id) + delta_px)
            .clamp(MIN_TERMINAL_FONT_PX, MAX_TERMINAL_FONT_PX);
        if (next - base).abs() < 0.05 {
            self.term_zoom.remove(&session_id);
        } else {
            self.term_zoom.insert(session_id, next);
        }
    }

    /// Resets a terminal session's zoom override back to the global base font size.
    pub fn reset_session_zoom(&mut self, session_id: Uuid) {
        self.term_zoom.remove(&session_id);
    }

    fn extract_selected_text(&self, session_id: Uuid) -> Option<String> {
        let (sel_sid, start, end) = self.term_selection?;
        if sel_sid != session_id || start == end {
            return None;
        }
        let text = self.core.sessions.extract_text_grid(session_id, start, end);
        (!text.is_empty()).then_some(text)
    }

    /// Copies the active selection of `session_id` to the system clipboard.
    ///
    /// Returns `true` when non-empty text was copied.
    pub fn copy_terminal_selection(&mut self, session_id: Uuid, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.extract_selected_text(session_id) else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        if self.core.settings.terminal.clear_selection_on_copy {
            self.term_selection = None;
            if self
                .selecting_terminal
                .is_some_and(|(sel_sid, _)| sel_sid == session_id)
            {
                self.selecting_terminal = None;
            }
        }
        self.push_toast("Copied terminal selection");
        true
    }

    /// Pastes `text` into `session_id`, honoring multi-line confirmation, bracketed paste,
    /// trailing-newline trimming, broadcast fan-out, and scroll-to-bottom on input.
    pub fn paste_text_to_session(
        &mut self,
        session_id: Uuid,
        text: String,
        cx: &mut Context<Self>,
    ) {
        if text.is_empty() {
            return;
        }
        if self.core.settings.terminal.confirm_multiline_paste
            && (text.contains('\n') || text.contains('\r'))
        {
            let line_count = text.lines().count().max(2);
            self.request_confirm(PendingConfirmAction::MultilinePaste {
                session_id,
                text,
                line_count,
            });
            cx.notify();
            return;
        }

        self.term_selection = None;
        let trim = self.core.settings.terminal.trim_trailing_newline_on_paste;
        let scroll_bottom = self.core.settings.terminal.scroll_to_bottom_on_input;
        if self.core.is_broadcast_active() {
            for target_id in self.core.broadcast.dispatchable_targets() {
                let bytes = self
                    .core
                    .sessions
                    .format_paste_bytes(target_id, &text, trim);
                if self.core.write_session_input(target_id, &bytes) && scroll_bottom {
                    self.core.sessions.scroll_to_bottom(target_id);
                }
            }
        } else {
            let bytes = self
                .core
                .sessions
                .format_paste_bytes(session_id, &text, trim);
            if self.core.write_session_input(session_id, &bytes) && scroll_bottom {
                self.core.sessions.scroll_to_bottom(session_id);
            }
        }
        cx.notify();
    }

    /// Reads the system clipboard and pastes any text into `session_id`.
    pub fn paste_clipboard_to_session(&mut self, session_id: Uuid, cx: &mut Context<Self>) {
        if let Some(item) = cx.read_from_clipboard()
            && let Some(text) = item.text()
            && !text.is_empty()
        {
            self.paste_text_to_session(session_id, text, cx);
        }
    }

    /// Selects the entire scrollback + visible grid buffer for `session_id`.
    pub fn select_all_terminal(&mut self, session_id: Uuid) {
        if let Some((start, end)) = self.core.sessions.select_all_range(session_id) {
            self.term_selection = Some((session_id, start, end));
            self.selecting_terminal = None;
        }
    }

    /// Clears scrollback history for `session_id` and invalidates any stale selection/search hits.
    pub fn clear_terminal_scrollback(&mut self, session_id: Uuid) {
        self.core.sessions.clear_scrollback(session_id);
        if self
            .term_selection
            .is_some_and(|(sel_sid, _, _)| sel_sid == session_id)
        {
            self.term_selection = None;
        }
        if self
            .selecting_terminal
            .is_some_and(|(sel_sid, _)| sel_sid == session_id)
        {
            self.selecting_terminal = None;
        }
        if self.term_search.get(&session_id).is_some_and(|s| s.open) {
            self.refresh_terminal_search(session_id);
        }
        self.push_toast("Cleared terminal scrollback");
    }

    /// Opens the floating right-click context menu for `session_id` at `position`.
    pub fn open_terminal_context_menu(
        &mut self,
        session_id: Uuid,
        position: Point<Pixels>,
        link_url: Option<String>,
        allow_splits: bool,
    ) {
        let has_selection = self
            .term_selection
            .is_some_and(|(sel_sid, start, end)| sel_sid == session_id && start != end);
        let is_zoomed = self.term_zoom.contains_key(&session_id);
        let is_popped_out = self.is_session_detached(session_id);
        let mut state = TerminalContextMenuState {
            session_id,
            position,
            link_url,
            has_selection,
            is_zoomed,
            is_popped_out,
            allow_splits,
            selected_index: 0,
        };
        let entries = state.entries();
        if let Some(first_enabled) = entries.iter().position(|entry| entry.enabled) {
            state.selected_index = first_enabled;
        }
        self.term_context_menu = Some(state);
    }

    /// Dismisses the floating terminal context menu if open.
    pub fn dismiss_terminal_context_menu(&mut self) {
        self.term_context_menu = None;
    }

    /// Opens and focuses the pane-scoped search bar for `session_id`.
    pub fn open_terminal_search(&mut self, session_id: Uuid) {
        for (sid, search) in &mut self.term_search {
            if *sid != session_id {
                search.focused = false;
            }
        }
        let state = self.term_search.entry(session_id).or_default();
        state.open_and_focus();
        self.refresh_terminal_search(session_id);
    }

    /// Closes the pane-scoped search bar for `session_id`.
    pub fn close_terminal_search(&mut self, session_id: Uuid) {
        if let Some(state) = self.term_search.get_mut(&session_id) {
            state.close();
        }
    }

    /// Recomputes scrollback search matches for `session_id` and scrolls to the active match.
    pub fn refresh_terminal_search(&mut self, session_id: Uuid) {
        let Some((query, case_sensitive, use_regex)) = self
            .term_search
            .get(&session_id)
            .map(|s| (s.query.value.clone(), s.case_sensitive, s.use_regex))
        else {
            return;
        };

        let invalid_regex = use_regex
            && !query.is_empty()
            && !SessionManager::is_valid_search_regex(&query, case_sensitive);

        let matches = if query.is_empty() || invalid_regex {
            Vec::new()
        } else {
            self.core
                .sessions
                .search_scrollback(session_id, &query, case_sensitive, use_regex)
        };

        let target_line = if let Some(state) = self.term_search.get_mut(&session_id) {
            state.invalid_regex = invalid_regex;
            state.matches = matches;
            if state.matches.is_empty() {
                state.active_index = 0;
                None
            } else {
                if state.active_index >= state.matches.len() {
                    state.active_index = state.matches.len() - 1;
                }
                state.active_match().map(|m| m.line)
            }
        } else {
            None
        };

        if let Some(line) = target_line {
            self.core.sessions.scroll_to_line(session_id, line);
        }
    }

    /// Advances (`forward == true`) or rewinds (`forward == false`) the active search match.
    pub fn step_terminal_search(&mut self, session_id: Uuid, forward: bool) {
        let target_line = self.term_search.get_mut(&session_id).and_then(|state| {
            if forward {
                state.next_match()
            } else {
                state.prev_match()
            }
        });
        if let Some(line) = target_line {
            self.core.sessions.scroll_to_line(session_id, line);
        }
    }

    /// Toggles case sensitivity for `session_id`'s search bar and refreshes matches.
    pub fn toggle_terminal_search_case(&mut self, session_id: Uuid) {
        let state = self.term_search.entry(session_id).or_default();
        state.case_sensitive = !state.case_sensitive;
        self.refresh_terminal_search(session_id);
    }

    /// Toggles regular expression mode for `session_id`'s search bar and refreshes matches.
    pub fn toggle_terminal_search_regex(&mut self, session_id: Uuid) {
        let state = self.term_search.entry(session_id).or_default();
        state.use_regex = !state.use_regex;
        self.refresh_terminal_search(session_id);
    }

    /// Opens an HTTP/HTTPS/mailto terminal hyperlink in the OS default handler, toasting on error.
    pub fn open_terminal_link(&mut self, url: &str) {
        if let Err(err) = open_terminal_url(url) {
            self.push_toast_with_level(ToastLevel::Error, format!("Failed to open link: {err}"));
        }
    }

    /// Executes an action selected from the terminal right-click context menu.
    pub fn execute_terminal_menu_action(
        &mut self,
        session_id: Uuid,
        action: TerminalMenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_terminal_context_menu();

        match action {
            TerminalMenuAction::OpenLink(url) => {
                self.open_terminal_link(&url);
            }
            TerminalMenuAction::CopyLink(url) => {
                cx.write_to_clipboard(ClipboardItem::new_string(url));
                self.push_toast("Copied link to clipboard");
            }
            TerminalMenuAction::Copy => {
                let _ = self.copy_terminal_selection(session_id, cx);
            }
            TerminalMenuAction::Paste => {
                self.paste_clipboard_to_session(session_id, cx);
            }
            TerminalMenuAction::SelectAll => {
                self.select_all_terminal(session_id);
            }
            TerminalMenuAction::Find => {
                self.open_terminal_search(session_id);
                window.focus(&self.focus_handle, cx);
            }
            TerminalMenuAction::ClearScrollback => {
                self.clear_terminal_scrollback(session_id);
            }
            TerminalMenuAction::ResetZoom => {
                self.reset_session_zoom(session_id);
            }
            TerminalMenuAction::SplitRight | TerminalMenuAction::SplitDown => {
                let target_panes = (self.focus_pane_count + 1).min(4);
                self.focus_pane_count = target_panes;
                if self.core.mode != WorkspaceMode::Focus {
                    self.core.set_mode(WorkspaceMode::Focus);
                }
                let open_count = self.core.sessions.list_sessions().len();
                if open_count < target_panes {
                    let _ = self.core.spawn_local_shell("shell");
                }
                window.focus(&self.focus_handle, cx);
            }
            TerminalMenuAction::TogglePopOut => {
                if self.is_session_detached(session_id) {
                    self.reattach_session(session_id, window, cx);
                } else {
                    self.detach_session(session_id, cx);
                }
            }
            TerminalMenuAction::ExplainWithAi => {
                let Some(selected) = self.extract_selected_text(session_id) else {
                    self.push_toast_with_level(ToastLevel::Warning, "No terminal text selected");
                    return;
                };
                self.core.set_overlay(OverlayKind::None);
                self.clear_all_field_focus();
                self.ai_intent_field
                    .set_value(format!("Explain this terminal output:\n\n{selected}"));
                self.ai_jail_tab = 2;
                self.ai_intent_focused = true;
                let ws_name = self.core.active_workspace.clone();
                self.core.ai_control.refresh_for_workspace(&ws_name);
                self.core.set_mode(WorkspaceMode::AiJail);
                self.push_toast("Selection loaded into AI Assistant");
                window.focus(&self.focus_handle, cx);
            }
            TerminalMenuAction::SaveAsSnippet => {
                let Some(selected) = self.extract_selected_text(session_id) else {
                    self.push_toast_with_level(ToastLevel::Warning, "No terminal text selected");
                    return;
                };
                self.clear_all_field_focus();
                self.snippet_fields = default_snippet_fields();
                self.snippet_fields[1].set_value(selected);
                self.editing_snippet_id = None;
                self.snippet_form_open = true;
                self.snippet_risk_index = 0;
                self.snippet_active_field = Some(0);
                self.snippet_var_focused = false;
                self.core.set_overlay(OverlayKind::Snippets);
                self.motion
                    .trigger_overlay_enter(self.core.effects.reduced_motion);
                self.wake_animations();
                self.push_toast("Selection prefilled in new Snippet");
                window.focus(&self.focus_handle, cx);
            }
            TerminalMenuAction::BroadcastToFleet => {
                let Some(selected) = self.extract_selected_text(session_id) else {
                    self.push_toast_with_level(ToastLevel::Warning, "No terminal text selected");
                    return;
                };
                self.core.set_overlay(OverlayKind::None);
                self.clear_all_field_focus();
                self.batch_cmd_field.set_value(selected);
                self.batch_cmd_focused = true;
                if self.batch_selected_hosts.is_empty() {
                    let session_uri = self
                        .core
                        .sessions
                        .list_sessions()
                        .into_iter()
                        .find(|s| s.id == session_id)
                        .map(|s| s.host_uri);
                    let default_host = session_uri
                        .as_deref()
                        .and_then(|uri| self.core.fleet.iter().find(|h| h.host_uri == uri))
                        .or_else(|| self.core.fleet.first())
                        .map(|h| h.id);
                    if let Some(host_id) = default_host {
                        self.batch_selected_hosts.push(host_id);
                    }
                }
                self.core.set_mode(WorkspaceMode::Fleet);
                self.push_toast("Selection loaded into Broadcast composer (review before sending)");
                window.focus(&self.focus_handle, cx);
            }
        }
    }
}

/// Safely opens an `http://`, `https://`, or `mailto:` terminal hyperlink with the OS handler.
pub(crate) fn open_terminal_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("https://") {
        return bssh_gui_core::open_external_url(trimmed).map_err(|err| err.to_string());
    }
    if !(lower.starts_with("http://") || lower.starts_with("mailto:")) {
        return Err(format!(
            "refusing to open unsupported link scheme: {trimmed}"
        ));
    }

    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = Command::new("open");
        c.arg(trimmed);
        c
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = Command::new("cmd");
        c.args(["/C", "start", "", trimmed]);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let mut c = Command::new("xdg-open");
        c.arg(trimmed);
        c
    };

    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("failed to open external URL '{trimmed}': {err}"))
}
