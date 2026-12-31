//! Workspace presets, confirmation modal execution, snippet editing, Pair Ops auto-fill,
//! SFTP deep-linking, and live session recording actions for `BsshWorkspace`.

use bssh_gui_core::events::{OverlayKind, ToastLevel, WorkspaceMode};
use bssh_gui_core::settings_store::WorkspacePreset;
use gpui::Context;
use uuid::Uuid;

use crate::app::BsshWorkspace;
use crate::components::overlays::PendingConfirmAction;

impl BsshWorkspace {
    /// Applies a workspace module/dock preset, ensures active destinations remain valid, and persists.
    pub fn apply_workspace_preset(&mut self, preset: WorkspacePreset) {
        self.core.settings.apply_preset(preset);
        self.ensure_active_mode_enabled();
        self.persist_settings();
        self.push_toast_with_level(
            ToastLevel::Success,
            format!("Applied '{}' workspace preset", preset.label()),
        );
    }

    /// Ensures the active mode, overlay, and module sub-panels remain valid after toggling modules.
    pub fn ensure_active_mode_enabled(&mut self) {
        if !self.core.settings.modules.is_mode_enabled(self.core.mode) {
            self.core.set_mode(WorkspaceMode::Canvas);
        }
        let overlay_disabled = match self.core.overlay {
            OverlayKind::Tunnels => !self.core.settings.modules.tunnels,
            OverlayKind::Snippets => !self.core.settings.modules.snippets,
            OverlayKind::PairOps => !self.core.settings.modules.pair_ops,
            OverlayKind::None | OverlayKind::Spotlight | OverlayKind::Shortcuts => false,
        };
        if overlay_disabled {
            self.core.set_overlay(OverlayKind::None);
        }
        if !self.core.settings.modules.cloud_sources {
            self.fleet_sources_open = false;
            self.source_active_key = None;
            self.source_pending_remove = None;
        }
        if !self.core.settings.modules.teams && self.trust_tab == 3 {
            self.trust_tab = 0;
        }
    }

    /// Requests explicit confirmation for a destructive action, multi-line paste, or OSC 52
    /// clipboard read, or executes immediately when the corresponding safety setting is disabled.
    pub fn request_confirm(&mut self, action: PendingConfirmAction) {
        let should_prompt = match &action {
            PendingConfirmAction::MultilinePaste { .. } => {
                self.core.settings.terminal.confirm_multiline_paste
            }
            PendingConfirmAction::Osc52ClipboardRead { .. } => true,
            PendingConfirmAction::DeleteHost { .. }
            | PendingConfirmAction::DeleteRemotePath { .. }
            | PendingConfirmAction::DeleteSnippet { .. }
            | PendingConfirmAction::DeleteTunnel { .. }
            | PendingConfirmAction::DeleteScheduledJob { .. } => {
                self.core.settings.terminal.confirm_destructive_actions
            }
        };
        if !should_prompt {
            self.execute_confirm_without_clipboard(action);
            return;
        }
        self.pending_confirm = Some(action);
        self.motion
            .trigger_overlay_enter(self.core.effects.reduced_motion);
        self.wake_animations();
    }

    /// Executes the currently pending confirmed action (including clipboard-backed OSC 52 reads).
    pub fn execute_pending_confirm(&mut self, cx: &mut Context<Self>) {
        let Some(action) = self.pending_confirm.take() else {
            return;
        };

        if let PendingConfirmAction::Osc52ClipboardRead {
            session_id,
            session_title,
        } = action
        {
            let text = cx
                .read_from_clipboard()
                .and_then(|item| item.text())
                .unwrap_or_default();
            self.core
                .sessions
                .respond_osc52_clipboard(session_id, &text);
            self.push_toast(format!(
                "Granted clipboard read to '{session_title}' (OSC 52)"
            ));
            return;
        }

        self.execute_confirm_without_clipboard(action);
    }

    fn execute_confirm_without_clipboard(&mut self, action: PendingConfirmAction) {
        match action {
            PendingConfirmAction::DeleteHost { id, name } => {
                match self.core.delete_connection(id) {
                    Ok(_) => {
                        self.batch_selected_hosts.retain(|hid| *hid != id);
                        if self.sftp_selected_host_id == Some(id) {
                            self.sftp_selected_host_id = None;
                        }
                        self.push_toast(format!("Deleted host '{name}'"));
                    }
                    Err(err) => {
                        self.push_toast_with_level(
                            ToastLevel::Error,
                            format!("Delete failed ({name}): {err}"),
                        );
                    }
                }
            }
            PendingConfirmAction::DeleteRemotePath { path, name } => {
                self.core.remote_sftp.delete(path.clone());
                if self.selected_remote_file.as_deref() == Some(path.as_str()) {
                    self.selected_remote_file = None;
                }
                if self.sftp_rename_target.as_deref() == Some(path.as_str()) {
                    self.sftp_rename_target = None;
                    self.sftp_rename_focused = false;
                }
                self.push_toast(format!("Deleting remote entry: {name}"));
            }
            PendingConfirmAction::DeleteSnippet { id, name } => {
                match self.core.delete_snippet(id) {
                    Ok(()) => {
                        if self.editing_snippet_id == Some(id) {
                            self.editing_snippet_id = None;
                            self.snippet_form_open = false;
                        }
                        self.push_toast(format!("Deleted snippet \"{name}\""));
                    }
                    Err(err) => {
                        self.push_toast_with_level(
                            ToastLevel::Error,
                            format!("Delete snippet failed: {err}"),
                        );
                    }
                }
            }
            PendingConfirmAction::DeleteTunnel { id, name } => match self.core.delete_tunnel(id) {
                Ok(()) => self.push_toast(format!("Deleted tunnel '{name}'")),
                Err(err) => self.push_toast_with_level(
                    ToastLevel::Error,
                    format!("Delete tunnel failed: {err}"),
                ),
            },
            PendingConfirmAction::DeleteScheduledJob { id, name } => {
                match self.core.delete_scheduled_job(id) {
                    Ok(_) => {
                        if self.scheduler.selected_job_id == Some(id)
                            || self.scheduler.editing_job_id == Some(id)
                        {
                            self.scheduler.reset_to_idle();
                        }
                        self.push_toast(format!("Deleted scheduled job '{name}'"));
                    }
                    Err(err) => self.push_toast_with_level(
                        ToastLevel::Error,
                        format!("Delete job failed ({name}): {err}"),
                    ),
                }
            }
            PendingConfirmAction::MultilinePaste {
                session_id,
                text,
                line_count,
            } => {
                self.term_selection = None;
                let trim = self.core.settings.terminal.trim_trailing_newline_on_paste;
                let scroll_bottom = self.core.settings.terminal.scroll_to_bottom_on_input;
                let ok = if self.core.is_broadcast_active() {
                    let mut sent = 0usize;
                    for target_id in self.core.broadcast.dispatchable_targets() {
                        let bytes = self
                            .core
                            .sessions
                            .format_paste_bytes(target_id, &text, trim);
                        if self.core.write_session_input(target_id, &bytes) {
                            if scroll_bottom {
                                self.core.sessions.scroll_to_bottom(target_id);
                            }
                            sent += 1;
                        }
                    }
                    sent > 0
                } else {
                    let bytes = self
                        .core
                        .sessions
                        .format_paste_bytes(session_id, &text, trim);
                    let written = self.core.write_session_input(session_id, &bytes);
                    if written && scroll_bottom {
                        self.core.sessions.scroll_to_bottom(session_id);
                    }
                    written
                };
                if ok {
                    self.push_toast(format!("Pasted {line_count} lines into terminal"));
                } else {
                    self.push_toast_with_level(
                        ToastLevel::Warning,
                        "Target terminal session is no longer active",
                    );
                }
            }
            PendingConfirmAction::Osc52ClipboardRead { .. } => {}
        }
    }

    /// Loads an existing snippet into the Snippets drawer form for in-place editing.
    pub fn open_edit_snippet(&mut self, id: Uuid) {
        let Some(snippet) = self.core.snippets.iter().find(|s| s.id == id).cloned() else {
            self.push_toast_with_level(ToastLevel::Warning, "Snippet not found for editing");
            return;
        };
        self.snippet_fields[0].set_value(snippet.name);
        self.snippet_fields[1].set_value(snippet.command);
        self.snippet_fields[2].set_value(snippet.tags.join(", "));
        self.snippet_risk_index = match snippet.risk.to_ascii_lowercase().as_str() {
            "mutating" | "medium" => 1,
            "destructive" | "high" | "critical" => 2,
            _ => 0,
        };
        self.editing_snippet_id = Some(id);
        self.snippet_form_open = true;
        self.snippet_active_field = Some(0);
        self.snippet_var_focused = false;
    }

    /// Auto-fills Pair Ops Relay URL and Team ID from the active Teams E2E configuration.
    pub fn pair_autofill_from_teams(&mut self) {
        let teams = self.core.trust.snapshot().teams;
        let mut filled = 0usize;
        if let Some(raw_url) = teams.server_url.as_deref() {
            let trimmed = raw_url.trim().trim_end_matches('/');
            if !trimmed.is_empty() {
                let ws_base = if let Some(rest) = trimmed.strip_prefix("https://") {
                    format!("wss://{rest}")
                } else if let Some(rest) = trimmed.strip_prefix("http://") {
                    format!("ws://{rest}")
                } else {
                    trimmed.to_string()
                };
                let relay_url = if ws_base.ends_with("/pair") {
                    ws_base
                } else {
                    format!("{ws_base}/pair")
                };
                self.pair_fields[0].set_value(relay_url);
                filled += 1;
            }
        }
        if let Some(team_id) = teams.team_id {
            self.pair_fields[1].set_value(team_id.to_string());
            filled += 1;
        }
        if filled > 0 {
            self.push_toast_with_level(
                ToastLevel::Success,
                "Auto-filled Pair Ops relay & Team ID from Teams",
            );
        } else {
            self.push_toast_with_level(
                ToastLevel::Warning,
                "No Teams server or Team ID configured on this machine",
            );
        }
    }

    /// Switches to Files & SFTP mode and connects the remote browser to `host_id`.
    pub fn open_host_in_files(&mut self, id: Uuid) {
        if !self.core.settings.modules.files {
            self.push_toast_with_level(ToastLevel::Warning, "SFTP Files module is disabled");
            return;
        }
        self.core.set_mode(WorkspaceMode::Files);
        self.core.set_overlay(OverlayKind::None);
        self.clear_all_field_focus();
        self.sftp_selected_host_id = Some(id);
        match self.core.connect_sftp_for_host(id) {
            Ok(()) => self.push_toast("Connecting remote SFTP session…"),
            Err(err) => self
                .push_toast_with_level(ToastLevel::Error, format!("Failed to connect SFTP: {err}")),
        }
        self.wake_animations();
    }

    /// Starts or stops live asciicast v2 recording on the active terminal session.
    pub fn toggle_active_session_recording(&mut self) {
        let Some(sid) = self.core.active_session_id() else {
            self.push_toast_with_level(ToastLevel::Warning, "No active session to record");
            return;
        };
        if self.core.is_session_recording(sid) {
            if let Some(path) = self.core.stop_session_recording(sid) {
                self.push_toast_with_level(
                    ToastLevel::Success,
                    format!("Saved recording to {}", path.display()),
                );
            } else {
                self.push_toast("Stopped session recording");
            }
        } else {
            match self.core.start_session_recording(sid) {
                Ok(path) => self.push_toast_with_level(
                    ToastLevel::Success,
                    format!("Recording session to {}", path.display()),
                ),
                Err(err) => self.push_toast_with_level(
                    ToastLevel::Error,
                    format!("Failed to start recording: {err}"),
                ),
            }
        }
    }
}
