//! 8-field SSH connection modal open/edit/submit and console connect actions for `BsshWorkspace`.

use bssh_gui_core::app_core::ConnectionInput;
use bssh_gui_core::events::{OverlayKind, ToastLevel, WorkspaceMode};
use gpui::Context;
use uuid::Uuid;

use crate::app::BsshWorkspace;
use crate::app::helpers::{
    default_add_host_fields, detect_route_mode, format_host_for_route_mode, parse_ssh_uri_parts,
};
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
}
