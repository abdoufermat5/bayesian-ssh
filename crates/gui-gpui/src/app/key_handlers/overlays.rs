//! Overlay keyboard routing, paste dispatch, and Escape dismissal.

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use gpui::{Context, Keystroke, Window};

use crate::app::BsshWorkspace;
use crate::app::helpers::{clipboard_for_paste, paste_into_field};
use crate::components::overlays::{collect_spotlight_entries, execute_spotlight_entry};

impl BsshWorkspace {
    pub(super) fn route_overlay_key(
        &mut self,
        ks: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self.core.overlay {
            OverlayKind::Spotlight => {
                match ks.key.as_str() {
                    "escape" => {
                        self.spotlight_selected_index = 0;
                        self.core.set_overlay(OverlayKind::None);
                        cx.notify();
                    }
                    "up" => {
                        let count = collect_spotlight_entries(self).len();
                        if count > 0 {
                            let cur = self.spotlight_selected_index.min(count - 1);
                            self.spotlight_selected_index =
                                if cur == 0 { count - 1 } else { cur - 1 };
                            cx.notify();
                        }
                    }
                    "down" => {
                        let count = collect_spotlight_entries(self).len();
                        if count > 0 {
                            let cur = self.spotlight_selected_index.min(count - 1);
                            self.spotlight_selected_index = (cur + 1) % count;
                            cx.notify();
                        }
                    }
                    "enter" => {
                        let entries = collect_spotlight_entries(self);
                        if !entries.is_empty() {
                            let idx = self.spotlight_selected_index.min(entries.len() - 1);
                            let entry = entries[idx].clone();
                            execute_spotlight_entry(self, entry, window, cx);
                        } else {
                            self.push_toast("No matching items for Spotlight query");
                        }
                        cx.notify();
                    }
                    _ => {
                        let clip = clipboard_for_paste(ks, cx);
                        if self.spotlight_field.handle_key(ks, clip) {
                            self.spotlight_selected_index = 0;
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

    pub(in crate::app) fn handle_paste_action(&mut self, text: String, cx: &mut Context<Self>) {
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
            self.spotlight_selected_index = 0;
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

    pub(in crate::app) fn handle_close_overlay_action(&mut self, cx: &mut Context<Self>) {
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
