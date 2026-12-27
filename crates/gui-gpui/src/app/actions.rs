//! Workspace actions: popouts, workspace switcher, onboarding, host CRUD, Pair Ops, and settings.

use std::sync::atomic::Ordering;

use bayesian_ssh::services::ai::synthesis::{CommandSynthRequest, LlmBackend};
use bayesian_ssh::services::pqc::envelope::HybridRecipientKeypair;
use bssh_gui_core::events::{OverlayKind, ToastLevel, WorkspaceMode};
use bssh_gui_core::pair_client::PairClientConfig;
use bssh_gui_core::terminal::TerminalSessionSummary;
use gpui::{Bounds, Context, Window, prelude::*, px, size};
use uuid::Uuid;

use super::BsshWorkspace;
use super::helpers::{
    default_add_host_fields, llm_form_from_backend, parse_ssh_uri_parts, pqc_setting_from_policy,
};
use crate::components::text_input::TextFieldState;
use crate::components::window_chrome::client_window_options;
use crate::views::detached_terminal::DetachedTerminalWindow;

impl BsshWorkspace {
    /// Returns `true` when `session_id` is currently hosted in a detached popout window.
    pub fn is_session_detached(&self, session_id: Uuid) -> bool {
        self.detached_windows.contains_key(&session_id)
    }

    /// Detaches a live terminal session into its own native client-decorated GPU popout window.
    pub fn detach_session(&mut self, session_id: Uuid, cx: &mut Context<Self>) {
        if let Some(existing) = self.detached_windows.get(&session_id).copied() {
            let _ = existing.update(cx, |det, window, cx| {
                window.activate_window();
                window.focus(&det.focus_handle, cx);
                cx.notify();
            });
            return;
        }

        let Some(session) = self
            .core
            .sessions
            .list_sessions()
            .into_iter()
            .find(|s| s.id == session_id)
        else {
            self.push_toast_with_level(ToastLevel::Warning, "No active session to detach");
            return;
        };

        let sessions = self.core.sessions.clone();
        let bus = self.core.bus.clone();
        let parent = cx.entity();
        let bounds = Bounds::centered(None, size(px(960.0), px(640.0)), cx);
        let options = client_window_options(
            bounds,
            size(px(540.0), px(360.0)),
            "dev.bayesian.ssh.v3.popout",
        );

        let title = session.title.clone();
        let open_task = cx.open_window(options, move |window, cx| {
            cx.new(|cx| DetachedTerminalWindow::new(session_id, sessions, bus, parent, window, cx))
        });

        cx.spawn(async move |this, cx| match open_task.await {
            Ok(handle) => {
                let _ = this.update(cx, |ws, cx| {
                    ws.detached_windows.insert(session_id, handle);
                    ws.push_toast_with_level(ToastLevel::Info, format!("Detached popout: {title}"));
                    cx.notify();
                });
            }
            Err(err) => {
                let _ = this.update(cx, |ws, cx| {
                    ws.push_toast_with_level(
                        ToastLevel::Error,
                        format!("Failed to detach window: {err}"),
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Reattaches a detached terminal session back into the main workspace and closes its popout.
    pub fn reattach_session(
        &mut self,
        session_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(handle) = self.detached_windows.remove(&session_id) {
            let _ = handle.update(cx, |_det, popout_window, _cx| {
                popout_window.remove_window();
            });
        }
        self.core.set_active_session(session_id);
        if !matches!(self.core.mode, WorkspaceMode::Canvas | WorkspaceMode::Focus) {
            self.core.set_mode(WorkspaceMode::Canvas);
        }
        window.focus(&self.focus_handle, cx);
        let title = self
            .core
            .sessions
            .list_sessions()
            .into_iter()
            .find(|s| s.id == session_id)
            .map(|s| s.title)
            .unwrap_or_else(|| "session".to_string());
        self.push_toast_with_level(ToastLevel::Success, format!("Reattached session: {title}"));
    }

    /// Cleans up tracking when a detached popout window is closed directly.
    pub fn on_detached_window_closed(&mut self, session_id: Uuid) {
        self.detached_windows.remove(&session_id);
    }

    /// Routes terminal input through external protocol transports when active, else PTY.
    pub fn write_terminal_input(&self, session_id: Uuid, bytes: &[u8]) -> bool {
        self.core.write_session_input(session_id, bytes)
    }

    /// Resizes both the terminal grid/PTY and any external protocol transport stream.
    pub fn resize_terminal(&self, session_id: Uuid, cols: u16, rows: u16) {
        self.core.resize_session(session_id, cols, rows);
    }

    /// Closes a terminal session (including any external transport) and refocuses.
    pub fn close_terminal(&mut self, session_id: Uuid) {
        self.core.close_session_and_refocus(session_id);
    }

    /// Wakes the 60fps animation/toast ticker whenever a UI transition or toast begins.
    #[inline]
    pub fn wake_animations(&self) {
        self.animation_wake.store(true, Ordering::Release);
        self.animation_notify.notify_one();
    }

    /// Clamps a saved pixel sidebar width against the live window viewport so panels never crush.
    #[inline]
    pub fn clamp_panel_width(&self, desired: f32, min_w: f32, reserve_other: f32) -> f32 {
        let max_w = (self.last_viewport_width - reserve_other).max(min_w);
        desired.clamp(min_w, max_w)
    }

    /// Persists theme, GPU effects, sidebar state, PQC policy, and mux mode to `gui-settings.json`.
    pub fn persist_settings(&mut self) {
        self.core.settings.sidebar_open = self.sidebar_open;
        self.core.settings.pqc_policy = pqc_setting_from_policy(self.pqc_policy);
        if let Err(err) = self.core.save_settings() {
            self.push_toast_with_level(
                ToastLevel::Error,
                format!("Failed to save GUI settings: {err}"),
            );
        }
    }

    /// Resets the Add Connection form, opens the modal, and focuses field 0 (Name).
    pub fn open_add_host_modal(&mut self) {
        self.editing_host_id = None;
        self.add_host_fields = default_add_host_fields();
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

    /// Pre-populates the Add/Edit Connection modal with an existing fleet host and opens it.
    pub fn open_edit_host_modal(&mut self, host_id: Uuid) {
        let Some(item) = self.core.fleet.iter().find(|h| h.id == host_id).cloned() else {
            self.push_toast_with_level(ToastLevel::Warning, "Host not found for editing");
            return;
        };
        let (host, user, port) = parse_ssh_uri_parts(&item.host_uri);
        self.editing_host_id = Some(host_id);
        self.add_host_fields = [
            TextFieldState::with_value("prod-api-01", item.name),
            TextFieldState::with_value("10.0.1.42 or host.example.com", host),
            TextFieldState::with_value("ubuntu", user),
            TextFieldState::with_value("22", port.to_string()),
            TextFieldState::with_value("ops@bastion.example.com", item.bastion.unwrap_or_default()),
            TextFieldState::with_value("prod, eu-west, postgres", item.tags.join(", ")),
        ];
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

    /// Validates and saves (or updates when `editing_host_id` is set) the connection modal into SQLite.
    pub fn submit_add_host_form(&mut self) -> bool {
        let raw_name = self.add_host_fields[0].value.trim().to_string();
        let host = self.add_host_fields[1].value.trim().to_string();
        if host.is_empty() {
            self.add_host_active_field = 1;
            self.push_toast("Host / IP is required");
            return false;
        }
        let name = if raw_name.is_empty() {
            host.clone()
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

        let raw_bastion = self.add_host_fields[4].value.trim();
        let bastion = (!raw_bastion.is_empty()).then(|| raw_bastion.to_string());
        let tags: Vec<String> = self.add_host_fields[5]
            .value
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();

        let editing = self.editing_host_id;
        let result = match editing {
            Some(edit_id) => self
                .core
                .update_connection(edit_id, name, host, user, port, bastion, tags),
            None => self
                .core
                .create_connection(name, host, user, port, bastion, tags),
        };

        match result {
            Ok(item) => {
                self.add_host_open = false;
                self.editing_host_id = None;
                self.add_host_fields = default_add_host_fields();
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

    /// Backwards-compatible alias for [`Self::submit_add_host_form`].
    pub fn submit_add_host(&mut self) -> bool {
        self.submit_add_host_form()
    }

    /// Starts hosting a live E2E-encrypted Pair Ops relay room from `pair_fields`.
    pub fn pair_host_room(&mut self) {
        let Some(cfg) = self.build_pair_config() else {
            return;
        };
        self.core.pair_ops.start_room();
        self.core.pair_client.host_room(cfg, Vec::new());
        self.push_toast("Pair Ops: hosting encrypted relay room…");
        self.wake_animations();
    }

    /// Joins an existing E2E-encrypted Pair Ops relay room using `pair_fields[2]` (Room UUID).
    pub fn pair_join_room(&mut self) {
        let Some(cfg) = self.build_pair_config() else {
            return;
        };
        let raw_room = self.pair_fields[2].value.trim();
        let Ok(room_id) = Uuid::parse_str(raw_room) else {
            self.pair_active_field = Some(2);
            self.push_toast_with_level(ToastLevel::Warning, "Enter a valid Room UUID to join");
            return;
        };
        let keypair = HybridRecipientKeypair::generate();
        self.core.pair_client.join_room(cfg, room_id, keypair);
        self.push_toast(format!("Pair Ops: joining room {room_id}…"));
        self.wake_animations();
    }

    fn build_pair_config(&mut self) -> Option<PairClientConfig> {
        let raw_relay = self.pair_fields[0].value.trim();
        let relay_url = if raw_relay.is_empty() {
            "wss://relay.bssh.local/pair".to_string()
        } else {
            raw_relay.to_string()
        };
        let raw_team = self.pair_fields[1].value.trim();
        let team_id = if raw_team.is_empty() {
            Uuid::new_v4()
        } else if let Ok(id) = Uuid::parse_str(raw_team) {
            id
        } else {
            self.pair_active_field = Some(1);
            self.push_toast_with_level(
                ToastLevel::Warning,
                "Team ID must be a valid UUID (or leave blank)",
            );
            return None;
        };
        let bearer_token = self.pair_fields[3].value.trim().to_string();
        let display_name = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_else(|_| "workstation".to_string());
        Some(PairClientConfig {
            relay_url,
            team_id,
            bearer_token,
            device_id: Uuid::new_v4(),
            display_name,
        })
    }

    /// Toggles a floating overlay off if already active, otherwise opens it with motion reveal.
    pub fn toggle_overlay(&mut self, kind: OverlayKind) {
        self.close_workspace_switcher();
        self.dock_hovered = false;
        if self.core.overlay == kind {
            self.core.set_overlay(OverlayKind::None);
        } else {
            self.core.set_overlay(kind);
            if kind != OverlayKind::None {
                self.motion
                    .trigger_overlay_enter(self.core.effects.reduced_motion);
                self.wake_animations();
            }
        }
    }

    /// Returns the currently active terminal session summary, if any.
    pub fn active_session(&self) -> Option<TerminalSessionSummary> {
        let active_id = self.core.active_session_id()?;
        self.core
            .sessions
            .list_sessions()
            .into_iter()
            .find(|s| s.id == active_id)
    }

    /// Pushes a quiet-luxury auto-dismissing in-app notification with inferred severity.
    pub fn push_toast(&mut self, message: impl Into<String>) {
        self.toasts.push_inferred(message);
        self.wake_animations();
    }

    /// Pushes an in-app notification with an explicit `ToastLevel`.
    pub fn push_toast_with_level(&mut self, level: ToastLevel, message: impl Into<String>) {
        self.toasts.push(level, message);
        self.wake_animations();
    }

    /// Synchronizes the Settings LLM provider form inputs from `self.core.ai_control.llm_backend`.
    pub fn sync_llm_form_from_core(&mut self) {
        let (kind, fields) = llm_form_from_backend(self.core.ai_control.llm_backend.as_ref());
        self.llm_provider_kind = kind;
        self.llm_fields = fields;
    }

    /// Switches the selected LLM provider kind in Settings and loads sensible defaults.
    pub fn select_llm_provider_kind(&mut self, kind: usize) {
        self.llm_provider_kind = kind.min(3);
        self.llm_active_field = None;
        match self.llm_provider_kind {
            1 => {
                self.llm_fields[0].set_value("http://127.0.0.1:11434");
                self.llm_fields[1].set_value("llama3.2");
                self.llm_fields[2].clear();
            }
            2 => {
                self.llm_fields[0].set_value("https://api.openai.com");
                self.llm_fields[1].set_value("gpt-4o-mini");
                self.llm_fields[2].set_value("OPENAI_API_KEY");
            }
            3 => {
                self.llm_fields[0].set_value("https://api.anthropic.com");
                self.llm_fields[1].set_value("claude-sonnet-4-20250514");
                self.llm_fields[2].set_value("ANTHROPIC_API_KEY");
            }
            _ => {}
        }
    }

    /// Validates and persists the Settings LLM provider form to the active workspace's `config.json`.
    pub fn save_llm_provider_settings(&mut self) {
        let endpoint = self.llm_fields[0].value.trim().to_string();
        let model = self.llm_fields[1].value.trim().to_string();
        let api_key_env = self.llm_fields[2].value.trim().to_string();

        let backend = match self.llm_provider_kind {
            0 => None,
            1 => {
                if endpoint.is_empty() || model.is_empty() {
                    self.push_toast_with_level(
                        ToastLevel::Warning,
                        "Ollama requires both an endpoint URL and a model name",
                    );
                    return;
                }
                Some(LlmBackend::Ollama { endpoint, model })
            }
            2 => {
                if endpoint.is_empty() || model.is_empty() || api_key_env.is_empty() {
                    self.push_toast_with_level(
                        ToastLevel::Warning,
                        "OpenAI-Compatible requires endpoint, model, and API key env-var name",
                    );
                    return;
                }
                Some(LlmBackend::OpenAiCompatible {
                    endpoint,
                    model,
                    api_key_env,
                })
            }
            _ => {
                if endpoint.is_empty() || model.is_empty() || api_key_env.is_empty() {
                    self.push_toast_with_level(
                        ToastLevel::Warning,
                        "Anthropic requires endpoint, model, and API key env-var name",
                    );
                    return;
                }
                Some(LlmBackend::Anthropic {
                    endpoint,
                    model,
                    api_key_env,
                })
            }
        };

        let ws_name = self.core.active_workspace.clone();
        match self.core.ai_control.set_llm_backend(&ws_name, backend) {
            Ok(()) => {
                let label = self.core.ai_control.llm_backend_label();
                self.push_toast_with_level(
                    ToastLevel::Success,
                    format!("Saved AI provider for '{ws_name}': {label}"),
                );
            }
            Err(err) => {
                self.push_toast_with_level(
                    ToastLevel::Error,
                    format!("Failed to save AI provider: {err}"),
                );
            }
        }
    }

    /// Triggers async natural-language command synthesis from `self.ai_intent_field`.
    pub fn trigger_command_synthesis(&mut self) {
        let intent = self.ai_intent_field.value.trim().to_string();
        if intent.is_empty() {
            self.push_toast_with_level(ToastLevel::Warning, "Enter an intent to synthesize");
            return;
        }
        let cwd = self
            .active_session()
            .and_then(|s| s.last_error_block.and_then(|b| b.cwd));
        self.core
            .ai_control
            .synthesize_command_async(CommandSynthRequest {
                intent,
                host_os: Some("linux".to_string()),
                cwd,
            });
    }
}
