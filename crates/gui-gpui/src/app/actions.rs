//! Workspace actions: popouts, workspace switcher, onboarding, host CRUD, Pair Ops, and settings.

use std::sync::atomic::Ordering;

use bayesian_ssh::services::pqc::envelope::HybridRecipientKeypair;
use bssh_gui_core::events::{OverlayKind, ToastLevel, WorkspaceMode};
use bssh_gui_core::pair_client::PairClientConfig;
use bssh_gui_core::terminal::TerminalSessionSummary;
use gpui::{Bounds, Context, Window, prelude::*, px, size};
use uuid::Uuid;

use super::BsshWorkspace;
use super::helpers::pqc_setting_from_policy;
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
        crate::components::terminal_element::evict_terminal_row_cache(session_id);
        self.core.close_session_and_refocus(session_id);
    }

    /// Updates whether the main GPUI window is open/visible (false when minimized to tray).
    pub fn set_window_visible(&mut self, visible: bool) {
        self.window_visible = visible;
        if visible {
            self.toasts.reset_tick_clock();
            self.wake_animations();
        } else {
            self.animation_wake.store(false, Ordering::Release);
            self.animation_slow_wake.store(false, Ordering::Release);
        }
    }

    /// Wakes the animation/toast ticker whenever a UI transition or toast begins.
    #[inline]
    pub fn wake_animations(&self) {
        if !self.window_visible {
            return;
        }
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
        self.spotlight_selected_index = 0;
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
}
