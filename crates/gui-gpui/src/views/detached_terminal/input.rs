//! Keyboard input routing and shortcut dispatch for detached terminal windows.

use gpui::{Context, KeyDownEvent, Keystroke, Window};

use super::DetachedTerminalWindow;
use crate::components::terminal_protocol::{
    encode_keystroke, should_smart_copy, should_smart_paste,
};

impl DetachedTerminalWindow {
    pub(super) fn handle_key_down(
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
}

fn is_paste_chord(ks: &Keystroke) -> bool {
    (ks.modifiers.control || ks.modifiers.platform)
        && !ks.modifiers.alt
        && ks.key.eq_ignore_ascii_case("v")
}
