//! Modular Workspace/Deck, 8-field Connection Modal, Confirmation, Snippets, Files,
//! Pair Ops auto-fill, and Live Session Recording actions for `BsshWorkspace`.

use bssh_gui_core::app_core::ConnectionInput;
use bssh_gui_core::events::{OverlayKind, ToastLevel, WorkspaceMode};
use bssh_gui_core::settings_store::WorkspacePreset;
use gpui::Context;
use uuid::Uuid;

use super::BsshWorkspace;
use super::helpers::{
    default_add_host_fields, detect_route_mode, format_host_for_route_mode, parse_ssh_uri_parts,
};
use crate::components::overlays::PendingConfirmAction;
use crate::components::text_input::TextFieldState;

impl BsshWorkspace {
    /// Resets the 8-field Add Connection form, opens the modal, and focuses field 0 (Name).
    pub fn open_add_host_modal(&mut self) {
        self.editing_host_id = None;
        self.add_host_fields = default_add_host_fields();
        self.add_host_active_field = 0;
        self.add_host_route_mode = 0;
        self.add_host_forward_agent = false;
        self.add_host_use_kerberos = false;
        self.add_host_jump_via_hypervisor = false;
        self.add_host_local_overrides.clear();
        self.add_host_is_synced = false;
        self.add_host_hypervisor_node = None;
        self.add_host_open = true;
        self.fleet_search_focused = false;
        self.dock_hovered = false;
        self.close_workspace_switcher();
        self.core.set_overlay(OverlayKind::None);
        self.motion
            .trigger_overlay_enter(self.core.effects.reduced_motion);
        self.wake_animations();
    }

    /// Closes the Add/Edit Connection modal and clears synced-host edit metadata.
    pub fn close_add_host_modal(&mut self) {
        self.add_host_open = false;
        self.editing_host_id = None;
        self.add_host_jump_via_hypervisor = false;
        self.add_host_local_overrides.clear();
        self.add_host_is_synced = false;
        self.add_host_hypervisor_node = None;
    }

    /// Pre-populates all 8 fields, route mode, auth toggles, and sync metadata from SQLite.
    pub fn open_edit_host_modal(&mut self, host_id: Uuid) {
        if let Some(conn) = self.core.get_connection(host_id) {
            let route_mode = detect_route_mode(&conn.host, conn.bastion.as_deref());
            self.editing_host_id = Some(host_id);
            self.add_host_is_synced = conn.source_id.is_some();
            self.add_host_local_overrides = conn.local_overrides.clone();
            self.add_host_jump_via_hypervisor = conn
                .provider_meta
                .as_ref()
                .is_some_and(|m| m.jump_via_hypervisor);
            self.add_host_hypervisor_node = conn
                .provider_meta
                .as_ref()
                .and_then(|m| m.node_host.clone().or_else(|| m.node.clone()))
                .filter(|s| !s.trim().is_empty());
            self.add_host_fields = [
                TextFieldState::with_value("prod-api-01", conn.name),
                TextFieldState::with_value("10.0.1.42 or host.example.com", conn.host),
                TextFieldState::with_value("ubuntu", conn.user),
                TextFieldState::with_value("22", conn.port.to_string()),
                TextFieldState::with_value("~/.ssh/id_ed25519", conn.key_path.unwrap_or_default()),
                TextFieldState::with_value(
                    "ops@bastion.example.com",
                    conn.bastion.unwrap_or_default(),
                ),
                TextFieldState::with_value("ops", conn.bastion_user.unwrap_or_default()),
                TextFieldState::with_value("prod, eu-west, postgres", conn.tags.join(", ")),
            ];
            self.add_host_route_mode = route_mode;
            self.add_host_forward_agent = conn.forward_agent;
            self.add_host_use_kerberos = conn.use_kerberos;
        } else if let Some(item) = self.core.fleet.iter().find(|h| h.id == host_id).cloned() {
            let (host, user, port) = parse_ssh_uri_parts(&item.host_uri);
            let route_mode = detect_route_mode(&host, item.bastion.as_deref());
            self.editing_host_id = Some(host_id);
            self.add_host_is_synced = item.source_id.is_some();
            self.add_host_local_overrides = item.local_overrides.clone();
            self.add_host_jump_via_hypervisor = item
                .provider_meta
                .as_ref()
                .is_some_and(|m| m.jump_via_hypervisor);
            self.add_host_hypervisor_node = item
                .provider_meta
                .as_ref()
                .and_then(|m| m.node_host.clone().or_else(|| m.node.clone()))
                .filter(|s| !s.trim().is_empty());
            self.add_host_fields = [
                TextFieldState::with_value("prod-api-01", item.name),
                TextFieldState::with_value("10.0.1.42 or host.example.com", host),
                TextFieldState::with_value("ubuntu", user),
                TextFieldState::with_value("22", port.to_string()),
                TextFieldState::new("~/.ssh/id_ed25519"),
                TextFieldState::with_value(
                    "ops@bastion.example.com",
                    item.bastion.unwrap_or_default(),
                ),
                TextFieldState::new("ops"),
                TextFieldState::with_value("prod, eu-west, postgres", item.tags.join(", ")),
            ];
            self.add_host_route_mode = route_mode;
            self.add_host_forward_agent = false;
            self.add_host_use_kerberos = false;
        } else {
            self.push_toast_with_level(ToastLevel::Warning, "Host not found for editing");
            return;
        }

        self.add_host_active_field = 0;
        self.add_host_open = true;
        self.fleet_search_focused = false;
        self.dock_hovered = false;
        self.close_workspace_switcher();
        self.core.set_overlay(OverlayKind::None);
        self.motion
            .trigger_overlay_enter(self.core.effects.reduced_motion);
        self.wake_animations();
    }

    /// Validates and saves (or updates when `editing_host_id` is set) the 8-field connection modal.
    pub fn submit_add_host_form(&mut self) -> bool {
        let raw_name = self.add_host_fields[0].value.trim().to_string();
        let raw_host = self.add_host_fields[1].value.trim().to_string();
        if raw_host.is_empty() {
            self.add_host_active_field = 1;
            self.push_toast("Host / Instance / URI is required");
            return false;
        }
        let host = format_host_for_route_mode(&raw_host, self.add_host_route_mode);
        let name = if raw_name.is_empty() {
            raw_host
        } else {
            raw_name
        };

        let raw_user = self.add_host_fields[2].value.trim().to_string();
        let user = if raw_user.is_empty() {
            std::env::var("USER").unwrap_or_else(|_| "root".to_string())
        } else {
            raw_user
        };

        let raw_port = self.add_host_fields[3].value.trim();
        let port = if raw_port.is_empty() {
            22
        } else {
            match raw_port.parse::<u16>() {
                Ok(p) if p > 0 => p,
                _ => {
                    self.add_host_active_field = 3;
                    self.push_toast("Port must be a number between 1 and 65535");
                    return false;
                }
            }
        };

        let raw_key = self.add_host_fields[4].value.trim();
        let key_path = (!raw_key.is_empty()).then(|| raw_key.to_string());

        let (bastion, bastion_user) = if self.add_host_route_mode <= 1 || self.add_host_is_synced {
            let b = self.add_host_fields[5].value.trim();
            let bu = self.add_host_fields[6].value.trim();
            (
                (!b.is_empty()).then(|| b.to_string()),
                (!bu.is_empty()).then(|| bu.to_string()),
            )
        } else {
            (None, None)
        };

        let tags: Vec<String> = self.add_host_fields[7]
            .value
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();

        let input = ConnectionInput {
            name,
            host,
            user,
            port,
            key_path,
            bastion,
            bastion_user,
            tags,
            forward_agent: self.add_host_forward_agent,
            use_kerberos: self.add_host_use_kerberos,
            jump_via_hypervisor: if self.add_host_is_synced {
                Some(self.add_host_jump_via_hypervisor)
            } else {
                None
            },
        };

        let editing = self.editing_host_id;
        let result = match editing {
            Some(edit_id) => self.core.update_connection_full(edit_id, input),
            None => self.core.create_connection_full(input),
        };

        match result {
            Ok(item) => {
                self.close_add_host_modal();
                self.add_host_fields = default_add_host_fields();
                self.add_host_route_mode = 0;
                self.add_host_forward_agent = false;
                self.add_host_use_kerberos = false;
                let verb = if editing.is_some() {
                    "Updated"
                } else {
                    "Saved"
                };
                self.push_toast(format!("{verb} SSH connection '{}'", item.name));
                true
            }
            Err(err) => {
                self.push_toast(format!("Failed to save connection: {err}"));
                false
            }
        }
    }

    /// Opens a host's out-of-band console URI and switches to Terminal Focus mode.
    pub fn connect_host_console(&mut self, host_id: Uuid, cx: &mut Context<Self>) {
        let host_name = self
            .core
            .fleet
            .iter()
            .find(|h| h.id == host_id)
            .map(|h| h.name.clone())
            .unwrap_or_else(|| "host".to_string());
        match self.core.connect_fleet_item_console(host_id) {
            Ok(_) => {
                self.core.set_mode(WorkspaceMode::Focus);
                self.push_toast(format!("Opened console for {host_name}"));
            }
            Err(err) => {
                self.push_toast_with_level(
                    ToastLevel::Error,
                    format!("Console failed ({host_name}): {err}"),
                );
            }
        }
        cx.notify();
    }

    /// Backwards-compatible alias for [`Self::submit_add_host_form`].
    pub fn submit_add_host(&mut self) -> bool {
        self.submit_add_host_form()
    }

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
            | PendingConfirmAction::DeleteTunnel { .. } => {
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
