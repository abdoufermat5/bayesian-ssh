//! Text-field keyboard routing for mode-specific inline inputs.

use bssh_gui_core::events::WorkspaceMode;
use gpui::{Context, Keystroke};

use super::BsshWorkspace;
use super::helpers::clipboard_for_paste;
impl BsshWorkspace {
    pub(super) fn route_mode_field_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        // Files & SFTP remote mkdir field
        if self.core.mode == WorkspaceMode::Files && self.sftp_mkdir_focused {
            match ks.key.as_str() {
                "escape" => {
                    self.sftp_mkdir_focused = false;
                    cx.notify();
                }
                "enter" => {
                    let name = self.sftp_mkdir_field.value.trim().to_string();
                    if !name.is_empty() {
                        self.core.remote_sftp.mkdir(name.clone());
                        self.sftp_mkdir_field.clear();
                        self.sftp_mkdir_focused = false;
                        self.push_toast(format!("Creating remote folder: {name}"));
                        cx.notify();
                    }
                }
                _ => {
                    let clip = clipboard_for_paste(ks, cx);
                    if self.sftp_mkdir_field.handle_key(ks, clip) {
                        cx.notify();
                    }
                }
            }
            return true;
        }

        // Fleet Search, Inventory Sources, and Batch Command fields
        if self.core.mode == WorkspaceMode::Fleet {
            if self.fleet_search_focused {
                if ks.key == "escape" {
                    self.fleet_search_focused = false;
                    cx.notify();
                } else {
                    let clip = clipboard_for_paste(ks, cx);
                    if self.fleet_search_field.handle_key(ks, clip) {
                        cx.notify();
                    }
                }
                return true;
            }
            if self.fleet_sources_open
                && let Some(idx) = self.source_active_field
            {
                match ks.key.as_str() {
                    "escape" => {
                        self.source_active_field = None;
                        cx.notify();
                    }
                    "tab" => {
                        self.source_active_field = Some(if idx == 0 { 1 } else { 0 });
                        cx.notify();
                    }
                    _ => {
                        let clip = clipboard_for_paste(ks, cx);
                        let field = if idx == 0 {
                            &mut self.source_name_field
                        } else {
                            &mut self.source_config_field
                        };
                        if field.handle_key(ks, clip) {
                            cx.notify();
                        }
                    }
                }
                return true;
            }
            if self.batch_cmd_focused {
                match ks.key.as_str() {
                    "escape" => {
                        self.batch_cmd_focused = false;
                        cx.notify();
                    }
                    "enter" => {
                        let cmd = self.batch_cmd_field.value.trim().to_string();
                        if !cmd.is_empty() && !self.batch_selected_hosts.is_empty() {
                            let ids = self.batch_selected_hosts.clone();
                            match self.core.run_batch_command(&ids, &cmd) {
                                Ok(summary) => {
                                    self.push_toast(format!("Batch complete: {summary}"));
                                }
                                Err(err) => {
                                    self.push_toast(format!("Batch failed: {err}"));
                                }
                            }
                            cx.notify();
                        }
                    }
                    _ => {
                        let clip = clipboard_for_paste(ks, cx);
                        if self.batch_cmd_field.handle_key(ks, clip) {
                            cx.notify();
                        }
                    }
                }
                return true;
            }
        }

        // AI Jail Sandbox Tester & NL Command Synthesizer
        if self.core.mode == WorkspaceMode::AiJail && self.ai_jail_tab == 2 {
            if self.ai_intent_focused {
                match ks.key.as_str() {
                    "escape" => {
                        self.ai_intent_focused = false;
                        cx.notify();
                    }
                    "enter" => {
                        self.trigger_command_synthesis();
                        cx.notify();
                    }
                    _ => {
                        let clip = clipboard_for_paste(ks, cx);
                        if self.ai_intent_field.handle_key(ks, clip) {
                            cx.notify();
                        }
                    }
                }
                return true;
            }
            if self.ai_sandbox_focused {
                if ks.key == "escape" {
                    self.ai_sandbox_focused = false;
                    cx.notify();
                } else {
                    let clip = clipboard_for_paste(ks, cx);
                    if self.ai_sandbox_field.handle_key(ks, clip) {
                        cx.notify();
                    }
                }
                return true;
            }
        }

        // Settings AI Provider input routing
        if self.core.mode == WorkspaceMode::Settings
            && let Some(idx) = self.llm_active_field
        {
            let max_fields = if self.llm_provider_kind == 1 { 2 } else { 3 };
            match ks.key.as_str() {
                "escape" => {
                    self.llm_active_field = None;
                    cx.notify();
                }
                "tab" => {
                    let next = if ks.modifiers.shift {
                        (idx + max_fields - 1) % max_fields
                    } else {
                        (idx + 1) % max_fields
                    };
                    self.llm_active_field = Some(next);
                    cx.notify();
                }
                "enter" => {
                    self.save_llm_provider_settings();
                    self.llm_active_field = None;
                    cx.notify();
                }
                _ => {
                    let clip = clipboard_for_paste(ks, cx);
                    if self.llm_fields[idx.min(2)].handle_key(ks, clip) {
                        cx.notify();
                    }
                }
            }
            return true;
        }

        false
    }
}
