//! Keyboard, paste, and focus-dismissal routing for Trust, Terminal Find, and Replay History fields.

use bssh_gui_core::events::WorkspaceMode;
use gpui::{Context, Keystroke};

use super::BsshWorkspace;
use super::helpers::{clipboard_for_paste, paste_into_field};

impl BsshWorkspace {
    pub(super) fn route_extra_mode_field_key(
        &mut self,
        ks: &Keystroke,
        cx: &mut Context<Self>,
    ) -> bool {
        // Settings -> Terminal & Logs custom font family input
        if self.core.mode == WorkspaceMode::Settings && self.terminal_font_focused {
            match ks.key.as_str() {
                "escape" => {
                    self.terminal_font_focused = false;
                    cx.notify();
                }
                "enter" => {
                    let font = self.terminal_font_field.value.trim().to_string();
                    let resolved = if font.is_empty() {
                        "JetBrains Mono".to_string()
                    } else {
                        font
                    };
                    self.terminal_font_field.set_value(resolved.clone());
                    self.core.settings.terminal.font_family = resolved;
                    self.terminal_font_focused = false;
                    self.persist_settings();
                    cx.notify();
                }
                _ => {
                    let clip = clipboard_for_paste(ks, cx);
                    if self.terminal_font_field.handle_key(ks, clip) {
                        let font = self.terminal_font_field.value.trim().to_string();
                        if !font.is_empty() {
                            self.core.settings.terminal.font_family = font;
                            self.persist_settings();
                        }
                        cx.notify();
                    }
                }
            }
            return true;
        }

        // Pane-scoped Terminal Search bar (Focus & Canvas)
        if matches!(self.core.mode, WorkspaceMode::Focus | WorkspaceMode::Canvas) {
            let search_sid = self
                .core
                .active_session_id()
                .filter(|sid| {
                    self.term_search
                        .get(sid)
                        .is_some_and(|s| s.open && s.focused)
                })
                .or_else(|| {
                    self.term_search
                        .iter()
                        .find(|(_, s)| s.open && s.focused)
                        .map(|(sid, _)| *sid)
                });
            if let Some(sid) = search_sid {
                match ks.key.as_str() {
                    "escape" => {
                        self.close_terminal_search(sid);
                        cx.notify();
                    }
                    "enter" => {
                        self.step_terminal_search(sid, !ks.modifiers.shift);
                        cx.notify();
                    }
                    _ => {
                        let clip = clipboard_for_paste(ks, cx);
                        let mutated = self
                            .term_search
                            .get_mut(&sid)
                            .is_some_and(|state| state.query.handle_key(ks, clip));
                        if mutated {
                            self.refresh_terminal_search(sid);
                            cx.notify();
                        }
                    }
                }
                return true;
            }
        }

        // Replay Connection History search field
        if self.core.mode == WorkspaceMode::Replay
            && self.replay_tab == 1
            && self.history_search_focused
        {
            if ks.key == "escape" {
                self.history_search_focused = false;
                cx.notify();
            } else {
                let clip = clipboard_for_paste(ks, cx);
                if self.history_search_field.handle_key(ks, clip) {
                    cx.notify();
                }
            }
            return true;
        }

        // Trust Workbench inline inputs (Keygen, Kerberos, Teams Vault)
        if self.core.mode == WorkspaceMode::Trust {
            if self.keygen_open && self.keygen_focused {
                match ks.key.as_str() {
                    "escape" => {
                        self.keygen_focused = false;
                        cx.notify();
                    }
                    "enter" => {
                        let name = self.keygen_name_field.value.trim().to_string();
                        if name.is_empty() {
                            self.push_toast("Enter a key name before generating");
                        } else {
                            let key_type = if self.keygen_type_index == 0 {
                                "ed25519"
                            } else {
                                "rsa"
                            };
                            let comment = format!("{name}@bayesian-ssh");
                            self.core.trust.generate_ssh_key(
                                name.clone(),
                                key_type.to_string(),
                                comment,
                            );
                            self.keygen_name_field.clear();
                            self.keygen_open = false;
                            self.keygen_focused = false;
                            self.push_toast(format!("Generating {key_type} key '{name}'"));
                        }
                        cx.notify();
                    }
                    _ => {
                        let clip = clipboard_for_paste(ks, cx);
                        if self.keygen_name_field.handle_key(ks, clip) {
                            cx.notify();
                        }
                    }
                }
                return true;
            }

            if let Some(idx) = self.krb_active_field {
                match ks.key.as_str() {
                    "escape" => {
                        self.krb_active_field = None;
                        cx.notify();
                    }
                    "tab" => {
                        self.krb_active_field = Some(if idx == 0 { 1 } else { 0 });
                        cx.notify();
                    }
                    "enter" => {
                        let principal = self.krb_principal_field.value.trim().to_string();
                        let password = self.krb_password_field.value.clone();
                        self.krb_password_field.clear();
                        if principal.is_empty() {
                            self.push_toast("Enter a Kerberos principal");
                        } else {
                            self.core.trust.kerberos_acquire(principal, password);
                            self.krb_active_field = None;
                            self.push_toast("Acquiring Kerberos ticket (kinit)");
                        }
                        cx.notify();
                    }
                    _ => {
                        let clip = clipboard_for_paste(ks, cx);
                        let field = if idx == 0 {
                            &mut self.krb_principal_field
                        } else {
                            &mut self.krb_password_field
                        };
                        if field.handle_key(ks, clip) {
                            cx.notify();
                        }
                    }
                }
                return true;
            }

            if self.teams_passphrase_focused {
                match ks.key.as_str() {
                    "escape" => {
                        self.teams_passphrase_focused = false;
                        cx.notify();
                    }
                    "enter" => {
                        let pass = self.teams_passphrase_field.value.clone();
                        self.teams_passphrase_field.clear();
                        if pass.is_empty() {
                            self.push_toast("Enter your Teams vault passphrase");
                        } else {
                            self.core.trust.unlock_teams_vault(pass);
                            self.teams_passphrase_focused = false;
                            self.push_toast("Unlocking Teams E2E vault");
                        }
                        cx.notify();
                    }
                    _ => {
                        let clip = clipboard_for_paste(ks, cx);
                        if self.teams_passphrase_field.handle_key(ks, clip) {
                            cx.notify();
                        }
                    }
                }
                return true;
            }
        }

        false
    }

    /// Pastes clipboard `text` into whichever mode-specific inline field currently has focus.
    pub(super) fn paste_mode_field(&mut self, text: String) -> bool {
        if self.core.mode == WorkspaceMode::Files {
            if self.sftp_path_focused {
                paste_into_field(&mut self.sftp_path_field, text);
                return true;
            }
            if self.sftp_filter_focused {
                paste_into_field(&mut self.sftp_filter_field, text);
                return true;
            }
            if self.sftp_rename_focused {
                paste_into_field(&mut self.sftp_rename_field, text);
                return true;
            }
            if self.sftp_mkdir_focused {
                paste_into_field(&mut self.sftp_mkdir_field, text);
                return true;
            }
        } else if self.core.mode == WorkspaceMode::Fleet {
            if self.fleet_search_focused {
                paste_into_field(&mut self.fleet_search_field, text);
                return true;
            }
            if self.bulk_bastion_open
                && let Some(idx) = self.bulk_bastion_active
            {
                let field = if idx == 0 {
                    &mut self.bulk_bastion_field
                } else {
                    &mut self.bulk_bastion_user_field
                };
                paste_into_field(field, text);
                return true;
            }
            if self.fleet_sources_open
                && let Some(active_key) = self.source_active_key.clone()
            {
                let field = if active_key == "__name__" {
                    &mut self.source_name_field
                } else {
                    self.source_form_fields.entry(active_key).or_default()
                };
                paste_into_field(field, text);
                return true;
            }
            if self.batch_cmd_focused {
                paste_into_field(&mut self.batch_cmd_field, text);
                return true;
            }
        } else if self.core.mode == WorkspaceMode::AiJail && self.ai_jail_tab == 2 {
            if self.ai_intent_focused {
                paste_into_field(&mut self.ai_intent_field, text);
                return true;
            }
            if self.ai_sandbox_focused {
                paste_into_field(&mut self.ai_sandbox_field, text);
                return true;
            }
        } else if self.core.mode == WorkspaceMode::Trust {
            if self.keygen_open && self.keygen_focused {
                paste_into_field(&mut self.keygen_name_field, text);
                return true;
            }
            if let Some(idx) = self.krb_active_field {
                let field = if idx == 0 {
                    &mut self.krb_principal_field
                } else {
                    &mut self.krb_password_field
                };
                paste_into_field(field, text);
                return true;
            }
            if self.teams_passphrase_focused {
                paste_into_field(&mut self.teams_passphrase_field, text);
                return true;
            }
        } else if matches!(self.core.mode, WorkspaceMode::Focus | WorkspaceMode::Canvas) {
            let search_sid = self
                .core
                .active_session_id()
                .filter(|sid| {
                    self.term_search
                        .get(sid)
                        .is_some_and(|s| s.open && s.focused)
                })
                .or_else(|| {
                    self.term_search
                        .iter()
                        .find(|(_, s)| s.open && s.focused)
                        .map(|(sid, _)| *sid)
                });
            if let Some(sid) = search_sid {
                if let Some(state) = self.term_search.get_mut(&sid) {
                    paste_into_field(&mut state.query, text);
                }
                self.refresh_terminal_search(sid);
                return true;
            }
        } else if self.core.mode == WorkspaceMode::Replay
            && self.replay_tab == 1
            && self.history_search_focused
        {
            paste_into_field(&mut self.history_search_field, text);
            return true;
        } else if self.core.mode == WorkspaceMode::Scheduler {
            return crate::views::scheduler::paste_scheduler_field(self, text);
        } else if self.core.mode == WorkspaceMode::Settings {
            if self.terminal_font_focused {
                paste_into_field(&mut self.terminal_font_field, text);
                let font = self.terminal_font_field.value.trim().to_string();
                if !font.is_empty() {
                    self.core.settings.terminal.font_family = font;
                    self.persist_settings();
                }
                return true;
            }
            if self.vault_passphrase_focused {
                paste_into_field(&mut self.vault_passphrase_field, text);
                return true;
            }
            if self.vault_secret_focused {
                paste_into_field(&mut self.vault_secret_field, text);
                return true;
            }
            if let Some(idx) = self.llm_active_field {
                paste_into_field(&mut self.llm_fields[idx.min(2)], text);
                return true;
            }
        }
        false
    }

    /// Dismisses the highest-priority inline mode field focus on Escape. Returns `true` if one was active.
    pub(super) fn dismiss_focused_mode_field(&mut self) -> bool {
        if matches!(self.core.mode, WorkspaceMode::Focus | WorkspaceMode::Canvas) {
            let open_sid = self
                .core
                .active_session_id()
                .filter(|sid| self.term_search.get(sid).is_some_and(|s| s.open))
                .or_else(|| {
                    self.term_search
                        .iter()
                        .find(|(_, s)| s.open)
                        .map(|(sid, _)| *sid)
                });
            if let Some(sid) = open_sid {
                self.close_terminal_search(sid);
                return true;
            }
        }
        if self.terminal_font_focused {
            self.terminal_font_focused = false;
            return true;
        }
        if self.sftp_rename_focused || self.sftp_rename_target.is_some() {
            self.sftp_rename_target = None;
            self.sftp_rename_focused = false;
            self.sftp_rename_field.clear();
            return true;
        }
        if self.sftp_path_focused {
            self.sftp_path_focused = false;
            return true;
        }
        if self.sftp_filter_focused {
            self.sftp_filter_focused = false;
            return true;
        }
        if self.sftp_mkdir_focused {
            self.sftp_mkdir_focused = false;
            return true;
        }
        if self.fleet_search_focused {
            self.fleet_search_focused = false;
            return true;
        }
        if self.bulk_bastion_active.is_some() {
            self.bulk_bastion_active = None;
            self.bulk_bastion_open = false;
            return true;
        }
        if self.source_active_key.is_some() {
            self.source_active_key = None;
            self.source_pending_remove = None;
            return true;
        }
        if self.batch_cmd_focused {
            self.batch_cmd_focused = false;
            return true;
        }
        if self.ai_intent_focused {
            self.ai_intent_focused = false;
            return true;
        }
        if self.ai_sandbox_focused {
            self.ai_sandbox_focused = false;
            return true;
        }
        if self.keygen_focused {
            self.keygen_focused = false;
            return true;
        }
        if self.krb_active_field.is_some() {
            self.krb_active_field = None;
            return true;
        }
        if self.teams_passphrase_focused {
            self.teams_passphrase_focused = false;
            return true;
        }
        if self.vault_passphrase_focused {
            self.vault_passphrase_focused = false;
            return true;
        }
        if self.vault_secret_focused {
            self.vault_secret_focused = false;
            return true;
        }
        if self.llm_active_field.is_some() {
            self.llm_active_field = None;
            return true;
        }
        if self.history_search_focused {
            self.history_search_focused = false;
            return true;
        }
        self.core.mode == WorkspaceMode::Scheduler
            && crate::views::scheduler::dismiss_scheduler_focus(self)
    }

    /// Clears every transient inline focus flag when switching workspace modes.
    pub(super) fn clear_all_field_focus(&mut self) {
        self.add_host_open = false;
        self.editing_host_id = None;
        self.fleet_search_focused = false;
        self.source_active_key = None;
        self.source_pending_remove = None;
        self.bulk_bastion_open = false;
        self.bulk_bastion_active = None;
        self.batch_cmd_focused = false;
        self.sftp_mkdir_focused = false;
        self.sftp_path_focused = false;
        self.sftp_filter_focused = false;
        self.sftp_rename_focused = false;
        self.snippet_var_focused = false;
        self.ai_sandbox_focused = false;
        self.ai_intent_focused = false;
        self.llm_active_field = None;
        self.vault_passphrase_focused = false;
        self.vault_secret_focused = false;
        self.keygen_focused = false;
        self.krb_active_field = None;
        self.teams_passphrase_focused = false;
        self.terminal_font_focused = false;
        self.term_context_menu = None;
        for search in self.term_search.values_mut() {
            search.focused = false;
        }
        self.history_search_focused = false;
        let _ = crate::views::scheduler::dismiss_scheduler_focus(self);
        self.dock_hovered = self.core.settings.dock_always_expanded;
    }
}
