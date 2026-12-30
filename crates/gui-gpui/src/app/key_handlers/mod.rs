//! Keyboard routing, paste dispatch, Escape dismissal, and terminal byte translation.

mod overlays;

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use gpui::{Context, KeyDownEvent, Window};

use super::BsshWorkspace;
use super::helpers::clipboard_for_paste;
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

        // 3b. Replay transport keyboard controls (Space play/pause, Left/Right ±5% seek)
        if self.core.overlay == OverlayKind::None
            && self.core.mode == WorkspaceMode::Replay
            && !self.history_search_focused
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && !ks.modifiers.platform
        {
            let selected_idx = self
                .selected_replay_index
                .min(self.core.replays.len().saturating_sub(1));
            match ks.key.as_str() {
                "space" if !self.core.replays.is_empty() => {
                    if !self.core.replay_player.is_loaded()
                        && self.core.load_replay_into_player(selected_idx).is_ok()
                    {
                        self.core.replay_player.set_speed(self.replay_speed);
                    }
                    self.replay_playing = !self.replay_playing;
                    if self.replay_playing {
                        self.wake_animations();
                    }
                    cx.notify();
                    return;
                }
                "left" | "right" if !self.core.replays.is_empty() => {
                    let delta = if ks.key.as_str() == "right" {
                        0.05
                    } else {
                        -0.05
                    };
                    if !self.core.replay_player.is_loaded()
                        && self.core.load_replay_into_player(selected_idx).is_ok()
                    {
                        self.core.replay_player.set_speed(self.replay_speed);
                    }
                    let next = (self.replay_progress + delta).clamp(0.0, 1.0);
                    self.core.replay_player.seek(next);
                    self.replay_progress = self.core.replay_player.progress_fraction();
                    cx.notify();
                    return;
                }
                _ => {}
            }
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
}
