//! Text-field keyboard routing for Files (SFTP), Fleet, AI Jail, and Settings inline inputs.

use bssh_gui_core::events::{ToastLevel, WorkspaceMode};
use bssh_gui_core::sftp::{join_remote_path, parent_remote_path};
use gpui::{Context, Keystroke};

use super::BsshWorkspace;
use super::helpers::clipboard_for_paste;

impl BsshWorkspace {
    pub(super) fn route_mode_field_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.core.mode == WorkspaceMode::Files && self.route_files_field_key(ks, cx) {
            return true;
        }
        if self.core.mode == WorkspaceMode::Fleet && self.route_fleet_field_key(ks, cx) {
            return true;
        }
        if self.core.mode == WorkspaceMode::AiJail
            && self.ai_jail_tab == 2
            && self.route_ai_field_key(ks, cx)
        {
            return true;
        }
        if self.core.mode == WorkspaceMode::Settings && self.route_settings_field_key(ks, cx) {
            return true;
        }
        self.route_extra_mode_field_key(ks, cx)
    }

    fn route_files_field_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.sftp_path_focused {
            match ks.key.as_str() {
                "escape" => {
                    self.sftp_path_focused = false;
                    cx.notify();
                }
                "enter" => {
                    let target = self.sftp_path_field.value.trim().to_string();
                    if !target.is_empty() {
                        self.core.remote_sftp.navigate_to(target);
                        self.selected_remote_file = None;
                        self.sftp_rename_target = None;
                        self.sftp_rename_focused = false;
                        self.sftp_path_focused = false;
                        cx.notify();
                    }
                }
                _ => {
                    let clip = clipboard_for_paste(ks, cx);
                    if self.sftp_path_field.handle_key(ks, clip) {
                        cx.notify();
                    }
                }
            }
            return true;
        }

        if self.sftp_filter_focused {
            if ks.key == "escape" {
                self.sftp_filter_focused = false;
                cx.notify();
            } else {
                let clip = clipboard_for_paste(ks, cx);
                if self.sftp_filter_field.handle_key(ks, clip) {
                    cx.notify();
                }
            }
            return true;
        }

        if self.sftp_rename_focused {
            match ks.key.as_str() {
                "escape" => {
                    self.sftp_rename_target = None;
                    self.sftp_rename_focused = false;
                    self.sftp_rename_field.clear();
                    cx.notify();
                }
                "enter" => {
                    if let Some(from) = self.sftp_rename_target.clone() {
                        let new_name = self.sftp_rename_field.value.trim().to_string();
                        if new_name.is_empty() {
                            self.push_toast("New filename cannot be empty");
                        } else {
                            let to_path = if new_name.starts_with('/') {
                                new_name.clone()
                            } else {
                                let parent = parent_remote_path(&from);
                                join_remote_path(&parent, &new_name)
                            };
                            self.core.remote_sftp.rename(from, to_path.clone());
                            self.selected_remote_file = Some(to_path);
                            self.sftp_rename_target = None;
                            self.sftp_rename_focused = false;
                            self.sftp_rename_field.clear();
                            self.push_toast(format!("Renaming remote entry to {new_name}"));
                        }
                        cx.notify();
                    }
                }
                _ => {
                    let clip = clipboard_for_paste(ks, cx);
                    if self.sftp_rename_field.handle_key(ks, clip) {
                        cx.notify();
                    }
                }
            }
            return true;
        }

        if self.sftp_mkdir_focused {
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

        false
    }

    fn route_fleet_field_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.bulk_bastion_open
            && let Some(idx) = self.bulk_bastion_active
        {
            match ks.key.as_str() {
                "escape" => {
                    self.bulk_bastion_open = false;
                    self.bulk_bastion_active = None;
                    cx.notify();
                }
                "tab" => {
                    self.bulk_bastion_active = Some(if idx == 0 { 1 } else { 0 });
                    cx.notify();
                }
                "enter" => {
                    let bastion = {
                        let trimmed = self.bulk_bastion_field.value.trim();
                        if trimmed.is_empty() {
                            None
                        } else {
                            Some(trimmed.to_string())
                        }
                    };
                    let bastion_user = {
                        let trimmed = self.bulk_bastion_user_field.value.trim();
                        if trimmed.is_empty() {
                            None
                        } else {
                            Some(trimmed.to_string())
                        }
                    };
                    let ids = self.batch_selected_hosts.clone();
                    match self.core.bulk_set_bastion(
                        &ids,
                        bastion.as_deref(),
                        bastion_user.as_deref(),
                    ) {
                        Ok(count) => {
                            let label = bastion.as_deref().unwrap_or("direct");
                            self.push_toast_with_level(
                                ToastLevel::Success,
                                format!("Updated bastion ({label}) for {count} host(s)"),
                            );
                        }
                        Err(err) => {
                            self.push_toast_with_level(
                                ToastLevel::Error,
                                format!("Bulk bastion update failed: {err}"),
                            );
                        }
                    }
                    self.bulk_bastion_open = false;
                    self.bulk_bastion_active = None;
                    cx.notify();
                }
                _ => {
                    let clip = clipboard_for_paste(ks, cx);
                    let field = if idx == 0 {
                        &mut self.bulk_bastion_field
                    } else {
                        &mut self.bulk_bastion_user_field
                    };
                    if field.handle_key(ks, clip) {
                        cx.notify();
                    }
                }
            }
            return true;
        }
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
            && let Some(active_key) = self.source_active_key.clone()
        {
            match ks.key.as_str() {
                "escape" => {
                    self.source_active_key = None;
                    self.source_pending_remove = None;
                    cx.notify();
                }
                "tab" => {
                    let keys = crate::views::fleet::sources_panel::visible_source_field_keys(self);
                    if !keys.is_empty() {
                        let cur = keys.iter().position(|k| k == &active_key).unwrap_or(0);
                        let next = if ks.modifiers.shift {
                            (cur + keys.len() - 1) % keys.len()
                        } else {
                            (cur + 1) % keys.len()
                        };
                        self.source_active_key = Some(keys[next].clone());
                    }
                    cx.notify();
                }
                "enter" => {
                    crate::views::fleet::sources_panel::submit_source_form(self);
                    cx.notify();
                }
                _ => {
                    let clip = clipboard_for_paste(ks, cx);
                    let handled = if active_key == "__name__" {
                        self.source_name_field.handle_key(ks, clip)
                    } else {
                        self.source_form_fields
                            .entry(active_key)
                            .or_default()
                            .handle_key(ks, clip)
                    };
                    if handled {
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
        false
    }

    fn route_ai_field_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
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
        false
    }

    fn route_settings_field_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.vault_passphrase_focused {
            match ks.key.as_str() {
                "escape" => {
                    self.vault_passphrase_focused = false;
                    cx.notify();
                }
                "enter" => {
                    let pass = self.vault_passphrase_field.value.clone();
                    match self.core.unlock_credential_vault(&pass) {
                        Ok(()) => {
                            self.vault_passphrase_field.clear();
                            self.vault_passphrase_focused = false;
                            self.push_toast_with_level(
                                ToastLevel::Success,
                                "Credential vault unlocked",
                            );
                        }
                        Err(err) => {
                            self.push_toast_with_level(
                                ToastLevel::Error,
                                format!("Failed to unlock vault: {err}"),
                            );
                        }
                    }
                    cx.notify();
                }
                _ => {
                    let clip = clipboard_for_paste(ks, cx);
                    if self.vault_passphrase_field.handle_key(ks, clip) {
                        cx.notify();
                    }
                }
            }
            return true;
        }

        if self.vault_secret_focused {
            match ks.key.as_str() {
                "escape" => {
                    self.vault_secret_focused = false;
                    cx.notify();
                }
                "enter" => {
                    if let Some(host) = self
                        .core
                        .fleet
                        .get(self.vault_host_index % self.core.fleet.len().max(1))
                    {
                        let host_id = host.id;
                        let secret = self.vault_secret_field.value.clone();
                        let is_bastion = self.vault_is_bastion;
                        match self.core.set_host_password(host_id, &secret, is_bastion) {
                            Ok(()) => {
                                self.vault_secret_field.clear();
                                self.vault_secret_focused = false;
                                self.push_toast_with_level(
                                    ToastLevel::Success,
                                    "Stored encrypted host password",
                                );
                            }
                            Err(err) => {
                                self.push_toast_with_level(
                                    ToastLevel::Error,
                                    format!("Failed to store password: {err}"),
                                );
                            }
                        }
                        cx.notify();
                    }
                }
                _ => {
                    let clip = clipboard_for_paste(ks, cx);
                    if self.vault_secret_field.handle_key(ks, clip) {
                        cx.notify();
                    }
                }
            }
            return true;
        }

        if let Some(idx) = self.llm_active_field {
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
