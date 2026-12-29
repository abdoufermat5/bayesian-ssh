//! Keyboard routing, paste dispatch, Escape dismissal, and terminal byte translation.

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use gpui::{Context, KeyDownEvent, Keystroke, Window};

use super::BsshWorkspace;
use super::helpers::{clipboard_for_paste, paste_into_field};
use crate::components::terminal_protocol::{
    encode_keystroke, should_smart_copy, should_smart_paste,
};

impl BsshWorkspace {
    pub(super) fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        if ks.modifiers.platform
            && !matches!(
                ks.key.as_str(),
                "v" | "V" | "u" | "U" | "a" | "A" | "e" | "E"
            )
        {
            return;
        }

        // 0. Destructive / Multi-line Paste Confirmation Modal routing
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

        // 0b. Terminal Right-Click Context Menu keyboard navigation
        if self.term_context_menu.is_some() {
            match ks.key.as_str() {
                "escape" => {
                    self.dismiss_terminal_context_menu();
                    cx.notify();
                }
                "up" => {
                    if let Some(menu) = self.term_context_menu.as_mut() {
                        menu.move_selection(-1);
                    }
                    cx.notify();
                }
                "down" => {
                    if let Some(menu) = self.term_context_menu.as_mut() {
                        menu.move_selection(1);
                    }
                    cx.notify();
                }
                "enter" => {
                    if let Some((sid, action)) = self
                        .term_context_menu
                        .as_ref()
                        .and_then(|menu| menu.selected_action().map(|a| (menu.session_id, a)))
                    {
                        self.execute_terminal_menu_action(sid, action, window, cx);
                    } else {
                        self.dismiss_terminal_context_menu();
                    }
                    cx.notify();
                }
                _ => {}
            }
            return;
        }

        // 1. Add / Edit Connection Modal input routing (8 fields: 0..=7)
        if self.add_host_open {
            match ks.key.as_str() {
                "escape" => {
                    self.add_host_open = false;
                    self.editing_host_id = None;
                    cx.notify();
                }
                "tab" => {
                    let mut next = self.add_host_active_field.min(7);
                    for _ in 0..8 {
                        next = if ks.modifiers.shift {
                            (next + 7) % 8
                        } else {
                            (next + 1) % 8
                        };
                        if self.add_host_route_mode <= 1 || !(next == 5 || next == 6) {
                            break;
                        }
                    }
                    self.add_host_active_field = next;
                    cx.notify();
                }
                "enter" => {
                    self.submit_add_host_form();
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                }
                _ => {
                    let idx = self.add_host_active_field.min(7);
                    let clip = clipboard_for_paste(ks, cx);
                    if self.add_host_fields[idx].handle_key(ks, clip) {
                        cx.notify();
                    }
                }
            }
            return;
        }

        // 1b. Workspace Switcher new-workspace input routing
        if self.workspace_switcher_open {
            match ks.key.as_str() {
                "escape" => {
                    self.close_workspace_switcher();
                    cx.notify();
                }
                "enter" if self.new_workspace_focused => {
                    self.submit_create_workspace();
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                }
                _ if self.new_workspace_focused => {
                    let clip = clipboard_for_paste(ks, cx);
                    if self.new_workspace_field.handle_key(ks, clip) {
                        cx.notify();
                    }
                }
                _ => {}
            }
            return;
        }

        // 1c. Onboarding Studio keyboard routing
        if self.onboarding_open {
            match ks.key.as_str() {
                "escape" => {
                    self.complete_onboarding();
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                }
                "enter" if self.onboarding_ws_focused && self.onboarding_step == 0 => {
                    self.apply_onboarding_workspace_if_changed();
                    self.set_onboarding_step(1);
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                }
                _ if self.onboarding_ws_focused && self.onboarding_step == 0 => {
                    let clip = clipboard_for_paste(ks, cx);
                    if self.onboarding_workspace_field.handle_key(ks, clip) {
                        cx.notify();
                    }
                }
                _ => {}
            }
            return;
        }

        // 2. Overlay input routing (Spotlight, Tunnels, Snippets, Pair Ops)
        if self.route_overlay_key(ks, window, cx) {
            return;
        }

        // 2b. Scheduler view keyboard routing
        if self.core.overlay == OverlayKind::None
            && self.core.mode == WorkspaceMode::Scheduler
            && crate::views::scheduler::handle_scheduler_key(self, ks, cx)
        {
            return;
        }

        // 2c. AI Assistant inline palette, panel composer, approval card, and express onboarding
        if self.route_ai_assistant_key(ks, window, cx) {
            return;
        }

        // 2d. Settings LLM model picker filter input
        if self.core.overlay == OverlayKind::None
            && self.core.mode == WorkspaceMode::Settings
            && self.llm_model_filter_focused
        {
            if ks.key == "escape" {
                self.llm_model_filter_focused = false;
                cx.notify();
            } else {
                let clip = clipboard_for_paste(ks, cx);
                if self.llm_model_filter_field.handle_key(ks, clip) {
                    cx.notify();
                }
            }
            return;
        }

        // 3. Mode-specific text field routing (Files, Fleet, AI Jail, Settings)
        if self.route_mode_field_key(ks, cx) {
            return;
        }

        // 4. Active Terminal PTY / external transport input routing
        if self.core.overlay == OverlayKind::None
            && matches!(self.core.mode, WorkspaceMode::Focus | WorkspaceMode::Canvas)
            && let Some(sid) = self.core.active_session_id()
        {
            // Scrollback navigation shortcuts (Shift+PgUp / PgDn / Home / End).
            if ks.modifiers.shift
                && !ks.modifiers.control
                && !ks.modifiers.alt
                && !ks.modifiers.platform
            {
                let page_rows = self
                    .core
                    .sessions
                    .grid_dimensions(sid)
                    .map(|(_, rows)| rows.saturating_sub(1).max(1) as i32)
                    .unwrap_or(20);
                match ks.key.as_str() {
                    "pageup" => {
                        self.core.sessions.scroll_display(sid, page_rows);
                        cx.notify();
                        return;
                    }
                    "pagedown" => {
                        self.core.sessions.scroll_display(sid, -page_rows);
                        cx.notify();
                        return;
                    }
                    "home" => {
                        self.core.sessions.scroll_to_top(sid);
                        cx.notify();
                        return;
                    }
                    "end" => {
                        self.core.sessions.scroll_to_bottom(sid);
                        cx.notify();
                        return;
                    }
                    _ => {}
                }
            }

            // Smart Ctrl+C / Ctrl+V clipboard shortcuts when enabled in Settings.
            let smart_cv = self.core.settings.terminal.smart_ctrl_c_v;
            let has_selection = self
                .term_selection
                .is_some_and(|(sel_sid, start, end)| sel_sid == sid && start != end);
            if should_smart_copy(smart_cv, ks, has_selection) {
                if self.copy_terminal_selection(sid, cx) {
                    cx.notify();
                }
                return;
            }
            if should_smart_paste(smart_cv, ks) {
                self.paste_clipboard_to_session(sid, cx);
                return;
            }

            let app_cursor = self.core.sessions.mode_flags(sid).app_cursor;
            if let Some(bytes) = encode_keystroke(ks, app_cursor) {
                if matches!(
                    self.core.ai_control.agent_session_state(sid).target,
                    bssh_gui_core::ai_control::AgentTarget::CurrentSession
                ) {
                    self.core.ai_control.notify_human_keystroke(sid);
                }
                self.term_selection = None;
                let scroll_bottom = self.core.settings.terminal.scroll_to_bottom_on_input;
                if self.core.send_input_active(&bytes) > 0 {
                    if scroll_bottom {
                        if self.core.is_broadcast_active() {
                            for target_id in self.core.broadcast.dispatchable_targets() {
                                self.core.sessions.scroll_to_bottom(target_id);
                            }
                        } else {
                            self.core.sessions.scroll_to_bottom(sid);
                        }
                    }
                    cx.notify();
                }
            }
        }
    }

    fn route_overlay_key(
        &mut self,
        ks: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self.core.overlay {
            OverlayKind::Spotlight => {
                match ks.key.as_str() {
                    "escape" => {
                        self.core.set_overlay(OverlayKind::None);
                        cx.notify();
                    }
                    "enter" => {
                        let filtered = self
                            .core
                            .spotlight_filter(&self.spotlight_field.value, self.spotlight_pq_only);
                        if let Some(target) = filtered.first() {
                            let name = target.name.clone();
                            let fleet_id = target.id;
                            match self.core.connect_fleet_item(fleet_id) {
                                Ok(_) => {
                                    window.focus(&self.focus_handle, cx);
                                    self.push_toast(format!("Connected to {name}"));
                                }
                                Err(err) => {
                                    self.push_toast(format!("Connect failed ({name}): {err}"));
                                }
                            }
                            self.core.set_overlay(OverlayKind::None);
                            self.spotlight_field.clear();
                        } else {
                            self.push_toast("No matching hosts for Spotlight query");
                        }
                        cx.notify();
                    }
                    _ => {
                        let clip = clipboard_for_paste(ks, cx);
                        if self.spotlight_field.handle_key(ks, clip) {
                            cx.notify();
                        }
                    }
                }
                true
            }
            OverlayKind::Tunnels if self.tunnel_form_open => {
                if let Some(idx) = self.tunnel_active_field {
                    match ks.key.as_str() {
                        "escape" => {
                            self.tunnel_active_field = None;
                            cx.notify();
                        }
                        "tab" => {
                            let count = if self.tunnel_kind_index == 2 { 2 } else { 4 };
                            let next = if ks.modifiers.shift {
                                (idx + count - 1) % count
                            } else {
                                (idx + 1) % count
                            };
                            self.tunnel_active_field = Some(next);
                            cx.notify();
                        }
                        _ => {
                            let clip = clipboard_for_paste(ks, cx);
                            if self.tunnel_fields[idx.min(3)].handle_key(ks, clip) {
                                cx.notify();
                            }
                        }
                    }
                    return true;
                }
                false
            }
            OverlayKind::Snippets => {
                if self.snippet_var_focused {
                    if ks.key == "escape" {
                        self.snippet_var_focused = false;
                        cx.notify();
                    } else {
                        let clip = clipboard_for_paste(ks, cx);
                        if self.snippet_var_field.handle_key(ks, clip) {
                            cx.notify();
                        }
                    }
                    return true;
                }
                if self.snippet_form_open
                    && let Some(idx) = self.snippet_active_field
                {
                    match ks.key.as_str() {
                        "escape" => {
                            self.snippet_active_field = None;
                            cx.notify();
                        }
                        "tab" => {
                            let next = if ks.modifiers.shift {
                                (idx + 2) % 3
                            } else {
                                (idx + 1) % 3
                            };
                            self.snippet_active_field = Some(next);
                            cx.notify();
                        }
                        _ => {
                            let clip = clipboard_for_paste(ks, cx);
                            if self.snippet_fields[idx.min(2)].handle_key(ks, clip) {
                                cx.notify();
                            }
                        }
                    }
                    return true;
                }
                false
            }
            OverlayKind::PairOps => {
                if let Some(idx) = self.pair_active_field {
                    match ks.key.as_str() {
                        "escape" => {
                            self.pair_active_field = None;
                            cx.notify();
                        }
                        "tab" => {
                            let next = if ks.modifiers.shift {
                                (idx + 3) % 4
                            } else {
                                (idx + 1) % 4
                            };
                            self.pair_active_field = Some(next);
                            cx.notify();
                        }
                        _ => {
                            let clip = clipboard_for_paste(ks, cx);
                            if self.pair_fields[idx.min(3)].handle_key(ks, clip) {
                                cx.notify();
                            }
                        }
                    }
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    pub(super) fn handle_paste_action(&mut self, text: String, cx: &mut Context<Self>) {
        if self.pending_confirm.is_some() {
            return;
        }
        if self.add_host_open {
            let idx = self.add_host_active_field.min(7);
            paste_into_field(&mut self.add_host_fields[idx], text);
        } else if self.workspace_switcher_open && self.new_workspace_focused {
            paste_into_field(&mut self.new_workspace_field, text);
        } else if self.onboarding_open && self.onboarding_ws_focused {
            paste_into_field(&mut self.onboarding_workspace_field, text);
        } else if self.core.overlay == OverlayKind::Spotlight {
            paste_into_field(&mut self.spotlight_field, text);
        } else if self.core.overlay == OverlayKind::Tunnels
            && self.tunnel_form_open
            && let Some(idx) = self.tunnel_active_field
        {
            paste_into_field(&mut self.tunnel_fields[idx.min(3)], text);
        } else if self.core.overlay == OverlayKind::Snippets && self.snippet_var_focused {
            paste_into_field(&mut self.snippet_var_field, text);
        } else if self.core.overlay == OverlayKind::Snippets
            && self.snippet_form_open
            && let Some(idx) = self.snippet_active_field
        {
            paste_into_field(&mut self.snippet_fields[idx.min(2)], text);
        } else if self.core.overlay == OverlayKind::PairOps
            && let Some(idx) = self.pair_active_field
        {
            paste_into_field(&mut self.pair_fields[idx.min(3)], text);
        } else if self.paste_ai_assistant_field(text.clone()) {
            // Handled by an active AI Assistant palette/panel/onboarding field.
        } else if self.core.mode == WorkspaceMode::Settings && self.llm_model_filter_focused {
            paste_into_field(&mut self.llm_model_filter_field, text);
        } else if self.paste_mode_field(text.clone()) {
            // Handled by an active mode-specific inline field.
        } else if self.core.overlay == OverlayKind::None
            && matches!(self.core.mode, WorkspaceMode::Focus | WorkspaceMode::Canvas)
        {
            if let Some(session_id) = self.core.active_session_id() {
                self.paste_text_to_session(session_id, text, cx);
            }
            return;
        } else {
            return;
        }
        cx.notify();
    }

    pub(super) fn handle_close_overlay_action(&mut self, cx: &mut Context<Self>) {
        let mut dismissed_ui = true;

        if self.pending_confirm.is_some() {
            self.pending_confirm = None;
        } else if self.term_context_menu.is_some() {
            self.dismiss_terminal_context_menu();
        } else if self.add_host_open {
            self.add_host_open = false;
            self.editing_host_id = None;
        } else if self.workspace_switcher_open {
            self.close_workspace_switcher();
        } else if self.onboarding_open {
            self.complete_onboarding();
        } else if self.core.overlay != OverlayKind::None {
            self.tunnel_active_field = None;
            self.snippet_active_field = None;
            self.snippet_var_focused = false;
            self.pair_active_field = None;
            self.core.set_overlay(OverlayKind::None);
        } else if self.dismiss_ai_assistant_focus() {
            // Dismissed AI Assistant palette or panel inline focus.
        } else if self.llm_model_filter_focused {
            self.llm_model_filter_focused = false;
        } else if self.dismiss_focused_mode_field() {
            // Dismissed focused inline field or find bar.
        } else if !self.toasts.is_empty() || self.last_diagnosis.is_some() {
            self.toasts.clear();
            self.last_diagnosis = None;
            self.core.ai_control.clear_diagnosis();
        } else {
            dismissed_ui = false;
        }

        if !dismissed_ui && matches!(self.core.mode, WorkspaceMode::Canvas | WorkspaceMode::Focus) {
            let _ = self.core.send_input_active(b"\x1b");
        }
        cx.notify();
    }
}
