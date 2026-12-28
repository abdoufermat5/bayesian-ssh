//! Workspace switcher and first-run onboarding actions.

use bssh_gui_core::events::{OverlayKind, ToastLevel, WorkspaceMode};
use gpui::Context;

use super::BsshWorkspace;

impl BsshWorkspace {
    /// Toggles the top-left Workspace Switcher popover with smooth fade/slide motion.
    pub fn toggle_workspace_switcher(&mut self) {
        if self.workspace_switcher_open {
            self.close_workspace_switcher();
        } else {
            self.core.refresh_workspaces();
            self.core.set_overlay(OverlayKind::None);
            self.add_host_open = false;
            self.editing_host_id = None;
            self.fleet_search_focused = false;
            self.new_workspace_focused = false;
            self.dock_hovered = false;
            self.workspace_switcher_open = true;
            self.motion.switcher_open.set_target(1.0);
            self.wake_animations();
        }
    }

    /// Smoothly closes the Workspace Switcher popover.
    pub fn close_workspace_switcher(&mut self) {
        self.workspace_switcher_open = false;
        self.pending_workspace_switch = None;
        self.new_workspace_focused = false;
        self.motion.switcher_open.set_target(0.0);
        self.wake_animations();
    }

    /// Requests a workspace switch or creation, pausing for inline confirmation if dangerous
    /// cross-workspace operations (Broadcast, Pair Ops, pending AI proposals) are active.
    pub fn request_workspace_switch(&mut self, name: String, create_new: bool) {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            self.new_workspace_focused = true;
            self.push_toast_with_level(ToastLevel::Warning, "Workspace name is required");
            return;
        }
        if !create_new && trimmed == self.core.active_workspace {
            self.close_workspace_switcher();
            return;
        }
        if self
            .core
            .inspect_workspace_switch_impact()
            .requires_confirmation()
        {
            self.pending_workspace_switch = Some((trimmed, create_new));
            self.new_workspace_focused = false;
            return;
        }
        self.execute_workspace_switch(&trimmed, create_new);
    }

    /// Executes a workspace switch/create and cleanly resets all workspace-scoped UI state.
    pub fn execute_workspace_switch(&mut self, name: &str, create_new: bool) {
        let res = if create_new {
            self.core.create_workspace(name)
        } else {
            self.core.switch_workspace(name)
        };
        match res {
            Ok(()) => {
                self.broadcast_prod_locked = true;
                self.batch_selected_hosts.clear();
                self.batch_cmd_focused = false;
                self.fleet_tag_filter = None;
                self.source_active_key = None;
                self.source_pending_remove = None;
                self.source_testing = false;
                self.bulk_bastion_open = false;
                self.bulk_bastion_active = None;
                self.selected_topology_node = None;
                self.hovered_topology_node = None;
                self.selected_ai_index = 0;
                self.ai_sandbox_focused = false;
                self.ai_intent_focused = false;
                self.llm_active_field = None;
                self.sync_llm_form_from_core();
                self.selected_replay_index = 0;
                self.replay_playing = false;
                self.history_search_focused = false;
                self.sftp_path_focused = false;
                self.sftp_filter_focused = false;
                self.sftp_mkdir_focused = false;
                self.sftp_rename_target = None;
                self.sftp_rename_focused = false;
                self.editing_snippet_id = None;
                self.snippet_var_focused = false;
                self.pending_confirm = None;
                self.vault_passphrase_field.clear();
                self.vault_passphrase_focused = false;
                self.vault_secret_field.clear();
                self.vault_secret_focused = false;
                self.vault_host_index = 0;
                self.keygen_open = false;
                self.keygen_focused = false;
                self.krb_active_field = None;
                self.krb_password_field.clear();
                self.teams_passphrase_field.clear();
                self.teams_passphrase_focused = false;
                for search in self.term_search.values_mut() {
                    search.close();
                }
                self.term_context_menu = None;
                self.last_diagnosis = None;
                self.new_workspace_field.clear();
                self.pending_workspace_switch = None;
                self.onboarding_workspace_field.value = self.core.active_workspace.clone();
                self.onboarding_workspace_field.cursor =
                    self.onboarding_workspace_field.value.len();
                self.close_workspace_switcher();
                self.wake_animations();
            }
            Err(err) => {
                self.pending_workspace_switch = None;
                self.push_toast_with_level(
                    ToastLevel::Error,
                    format!("Workspace switch failed: {err}"),
                );
            }
        }
    }

    /// Closes all live sessions (and any detached popout windows) originating from other workspaces.
    pub fn close_foreign_workspace_sessions(&mut self, cx: &mut Context<Self>) {
        let active_ws = self.core.active_workspace.clone();
        let closed_ids = self
            .core
            .sessions
            .close_sessions_outside_workspace(&active_ws);
        for sid in &closed_ids {
            self.core.transports.close(*sid);
            if let Some(handle) = self.detached_windows.remove(sid) {
                let _ = handle.update(cx, |_det, popout_window, _cx| {
                    popout_window.remove_window();
                });
            }
            if self
                .term_selection
                .is_some_and(|(sel_sid, _, _)| sel_sid == *sid)
            {
                self.term_selection = None;
            }
            if self
                .selecting_terminal
                .is_some_and(|(sel_sid, _)| sel_sid == *sid)
            {
                self.selecting_terminal = None;
            }
        }
        if let Some(aid) = self.core.active_session_id()
            && closed_ids.contains(&aid)
        {
            self.core.close_session_and_refocus(aid);
        }
        if !closed_ids.is_empty() {
            self.push_toast_with_level(
                ToastLevel::Info,
                format!(
                    "Closed {} session(s) from other workspaces",
                    closed_ids.len()
                ),
            );
        }
    }

    /// Validates and creates a new isolated workspace from `new_workspace_field`.
    pub fn submit_create_workspace(&mut self) {
        let name = self.new_workspace_field.value.trim().to_string();
        self.request_workspace_switch(name, true);
    }

    /// Opens the 3-step Spatial Workstation Onboarding & Setup Guide.
    pub fn open_onboarding(&mut self) {
        self.core.refresh_workspaces();
        self.onboarding_ssh_preview = self.core.ssh_config_preview();
        self.onboarding_workspace_field.value = self.core.active_workspace.clone();
        self.onboarding_workspace_field.cursor = self.onboarding_workspace_field.value.len();
        self.onboarding_step = 0;
        self.onboarding_ws_focused = false;
        self.onboarding_open = true;
        self.dock_hovered = false;
        self.motion.dock_expand.set_target(0.0);
        self.core.set_overlay(OverlayKind::None);
        self.motion
            .trigger_onboarding_step(self.core.effects.reduced_motion);
        self.wake_animations();
    }

    /// Switches onboarding step with a smooth entrance reveal transition.
    pub fn set_onboarding_step(&mut self, step: usize) {
        let next = step.min(2);
        if next != self.onboarding_step {
            self.onboarding_step = next;
            self.onboarding_ws_focused = false;
            if next == 1 {
                self.onboarding_ssh_preview = self.core.ssh_config_preview();
            }
            self.motion
                .trigger_onboarding_step(self.core.effects.reduced_motion);
            self.wake_animations();
        }
    }

    /// Creates or switches to the workspace typed in Onboarding Step 1 if changed.
    pub fn apply_onboarding_workspace_if_changed(&mut self) {
        let desired = self.onboarding_workspace_field.value.trim().to_string();
        if desired.is_empty() || desired == self.core.active_workspace {
            return;
        }
        let exists = self.core.workspaces.iter().any(|w| w.name == desired);
        self.execute_workspace_switch(&desired, !exists);
    }

    /// Completes onboarding, persists the completion marker, and enters the Spatial Canvas.
    pub fn complete_onboarding(&mut self) {
        self.apply_onboarding_workspace_if_changed();
        self.core.mark_onboarding_completed();
        self.onboarding_open = false;
        self.onboarding_ws_focused = false;
        self.core.set_mode(WorkspaceMode::Canvas);
    }
}
