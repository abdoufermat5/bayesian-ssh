//! Root `BsshWorkspace` GPUI view, keyboard routing, collapsible Host Rail, and workstation shell.

use std::time::Duration;

use bayesian_ssh::services::ai::synthesis::ErrorDiagnosisResult;
use bssh_gui_core::app_core::AppCore;
use bssh_gui_core::events::{CoreEvent, OverlayKind, WorkspaceMode};
use bssh_gui_core::terminal::TerminalSessionSummary;
use gpui::{
    AnyElement, App, ClipboardItem, Context, FocusHandle, FontWeight, KeyBinding, KeyDownEvent,
    Keystroke, Modifiers, Task, Window, actions, div, prelude::*, px,
};
use uuid::Uuid;

use crate::components::badges::{
    ghost_button, icon_button, key_cap, pill_chip, primary_cta_button, risk_badge, section_eyebrow,
    status_dot,
};
use crate::components::dock::render_dock;
use crate::components::overlays::{render_active_overlay, render_add_host_modal};
use crate::components::text_input::TextFieldState;
use crate::components::top_bar::render_top_bar;
use crate::theme_bridge::{FONT_MONO, FONT_UI, PaletteTokens, PqcPolicy, icon, shadow_island};
use crate::views::ai_jail::render_ai_jail;
use crate::views::files::render_files;
use crate::views::fleet::render_fleet;
use crate::views::mission_control::render_mission_control;
use crate::views::replay::render_replay;
use crate::views::settings::render_settings;
use crate::views::terminal_focus::render_terminal_focus;
use crate::views::trust::render_trust;

actions!(
    bssh,
    [
        ToggleSpotlight,
        ToggleSidebar,
        NewLocalShell,
        CloseActiveSession,
        CopyTerminalSelection,
        PasteToTerminal,
        ModeFocus,
        ModeCanvas,
        ModeFleet,
        ModeFiles,
        ModeTrust,
        ModeAiJail,
        ModeReplay,
        ModeSettings,
        CloseOverlay,
    ]
);

/// Registers global keyboard shortcuts for the desktop SSH workstation.
pub fn bind_workspace_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-k", ToggleSpotlight, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-k", ToggleSpotlight, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-b", ToggleSidebar, Some("BsshWorkspace")),
        KeyBinding::new("cmd-b", ToggleSidebar, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-t", NewLocalShell, Some("BsshWorkspace")),
        KeyBinding::new("cmd-t", NewLocalShell, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-w", CloseActiveSession, Some("BsshWorkspace")),
        KeyBinding::new("cmd-w", CloseActiveSession, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-shift-c", CopyTerminalSelection, Some("BsshWorkspace")),
        KeyBinding::new("cmd-c", CopyTerminalSelection, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-shift-v", PasteToTerminal, Some("BsshWorkspace")),
        KeyBinding::new("cmd-v", PasteToTerminal, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-1", ModeFocus, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-2", ModeCanvas, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-3", ModeFleet, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-4", ModeFiles, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-5", ModeTrust, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-6", ModeAiJail, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-7", ModeReplay, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-,", ModeSettings, Some("BsshWorkspace")),
        KeyBinding::new("escape", CloseOverlay, Some("BsshWorkspace")),
    ]);
}

/// `(session_id, start_(col, row), end_(col, row))` for active terminal text selection.
pub type TermSelection = (Uuid, (usize, usize), (usize, usize));

/// Top-level GPU-accelerated SSH workstation state.
pub struct BsshWorkspace {
    pub core: AppCore,
    pub focus_handle: FocusHandle,
    pub sidebar_open: bool,
    pub add_host_open: bool,
    pub add_host_active_field: usize,
    pub add_host_fields: [TextFieldState; 6],
    pub spotlight_field: TextFieldState,
    pub spotlight_pq_only: bool,
    pub fleet_search_field: TextFieldState,
    pub fleet_search_focused: bool,
    pub fleet_source_filter: &'static str,
    pub fleet_pq_only: bool,
    pub batch_selected_hosts: Vec<Uuid>,
    pub focus_pane_count: usize,
    pub broadcast_prod_locked: bool,
    pub wire_route_mode: bool,
    pub selected_topology_node: Option<String>,
    pub selected_ai_index: usize,
    pub selected_replay_index: usize,
    pub replay_progress: f32,
    pub replay_playing: bool,
    pub pqc_policy: PqcPolicy,
    pub last_toast: Option<String>,
    pub last_diagnosis: Option<ErrorDiagnosisResult>,
    pub term_selection: Option<TermSelection>,
    pub selecting_terminal: Option<(Uuid, (usize, usize))>,
    _event_loop_task: Task<()>,
}

impl BsshWorkspace {
    /// Bootstraps the workspace from `AppCore::bootstrap()` and focuses the root key context.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut core = AppCore::bootstrap();
        let mut rx = core.bus.subscribe();
        // Ensure the user can type immediately in a live local shell on launch.
        if core.sessions.list_sessions().is_empty() {
            let _ = core.spawn_local_shell("shell");
        }
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let _event_loop_task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let mut needs_repaint = false;
                let mut toast_update: Option<String> = None;
                loop {
                    match rx.try_recv() {
                        Ok(CoreEvent::SessionOutput { .. })
                        | Ok(CoreEvent::CommandFinished { .. })
                        | Ok(CoreEvent::ThemeChanged(_))
                        | Ok(CoreEvent::ModeChanged(_))
                        | Ok(CoreEvent::PairOpsUpdated)
                        | Ok(CoreEvent::BroadcastDivergence { .. }) => {
                            needs_repaint = true;
                        }
                        Ok(CoreEvent::SessionExited { exit_code, .. }) => {
                            needs_repaint = true;
                            toast_update = Some(match exit_code {
                                Some(code) => format!("Shell session exited (status {code})"),
                                None => "Shell session exited".to_string(),
                            });
                        }
                        Ok(CoreEvent::Toast { message, .. }) => {
                            needs_repaint = true;
                            toast_update = Some(message);
                        }
                        Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {
                            needs_repaint = true;
                        }
                        Err(tokio::sync::broadcast::error::TryRecvError::Empty) => break,
                        Err(tokio::sync::broadcast::error::TryRecvError::Closed) => return,
                    }
                }
                if needs_repaint || toast_update.is_some() {
                    let ok = this
                        .update(cx, |ws, cx| {
                            if let Some(msg) = toast_update.take() {
                                ws.last_toast = Some(msg);
                            }
                            cx.notify();
                        })
                        .is_ok();
                    if !ok {
                        return;
                    }
                } else if this.upgrade().is_none() {
                    return;
                }
            }
        });

        Self {
            core,
            focus_handle,
            sidebar_open: true,
            add_host_open: false,
            add_host_active_field: 0,
            add_host_fields: default_add_host_fields(),
            spotlight_field: TextFieldState::new("Search hosts, tags, or URIs..."),
            spotlight_pq_only: false,
            fleet_search_field: TextFieldState::new("Filter hosts by name, URI, or tag..."),
            fleet_search_focused: false,
            fleet_source_filter: "All",
            fleet_pq_only: false,
            batch_selected_hosts: Vec::new(),
            focus_pane_count: 1,
            broadcast_prod_locked: true,
            wire_route_mode: false,
            selected_topology_node: None,
            selected_ai_index: 0,
            selected_replay_index: 0,
            replay_progress: 0.58,
            replay_playing: false,
            pqc_policy: PqcPolicy::Prefer,
            last_toast: None,
            last_diagnosis: None,
            term_selection: None,
            selecting_terminal: None,
            _event_loop_task,
        }
    }

    /// Resets the Add Connection form, opens the modal, and focuses field 0 (Name).
    pub fn open_add_host_modal(&mut self) {
        self.add_host_fields = default_add_host_fields();
        self.add_host_active_field = 0;
        self.add_host_open = true;
        self.fleet_search_focused = false;
        self.core.set_overlay(OverlayKind::None);
    }

    /// Validates and saves the Add Connection dialog inputs into SQLite via `AppCore`.
    pub fn submit_add_host(&mut self) -> bool {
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
        let bastion = if raw_bastion.is_empty() {
            None
        } else {
            Some(raw_bastion.to_string())
        };

        let tags: Vec<String> = self.add_host_fields[5]
            .value
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();

        match self
            .core
            .create_connection(name, host, user, port, bastion, tags)
        {
            Ok(item) => {
                self.add_host_open = false;
                self.add_host_fields = default_add_host_fields();
                self.push_toast(format!("Saved SSH connection '{}'", item.name));
                true
            }
            Err(err) => {
                self.push_toast(format!("Failed to save connection: {err}"));
                false
            }
        }
    }

    /// Toggles a floating overlay off if already active, otherwise opens it.
    pub fn toggle_overlay(&mut self, kind: OverlayKind) {
        if self.core.overlay == kind {
            self.core.set_overlay(OverlayKind::None);
        } else {
            self.core.set_overlay(kind);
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

    /// Updates the subtle floating status toast message.
    pub fn push_toast(&mut self, message: impl Into<String>) {
        self.last_toast = Some(message.into());
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        if ks.modifiers.platform {
            return;
        }

        // 1. Add Connection Modal input routing
        if self.add_host_open {
            match ks.key.as_str() {
                "escape" => {
                    self.add_host_open = false;
                    cx.notify();
                }
                "tab" => {
                    if ks.modifiers.shift {
                        self.add_host_active_field = (self.add_host_active_field + 5) % 6;
                    } else {
                        self.add_host_active_field = (self.add_host_active_field + 1) % 6;
                    }
                    cx.notify();
                }
                "enter" => {
                    self.submit_add_host();
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                }
                _ => {
                    let idx = self.add_host_active_field.min(5);
                    let clip = cx.read_from_clipboard().and_then(|item| item.text());
                    if self.add_host_fields[idx].handle_key(ks, clip) {
                        cx.notify();
                    }
                }
            }
            return;
        }

        // 2. Spotlight Command Palette input routing
        if self.core.overlay == OverlayKind::Spotlight {
            match ks.key.as_str() {
                "escape" => {
                    self.core.set_overlay(OverlayKind::None);
                    cx.notify();
                }
                "enter" => {
                    let filtered = self
                        .core
                        .spotlight_filter(&self.spotlight_field.value, self.spotlight_pq_only);
                    if let Some(target) = filtered.first() {
                        let name = target.name.clone();
                        let fleet_id = target.id;
                        match self.core.connect_fleet_item(fleet_id) {
                            Ok(_) => {
                                window.focus(&self.focus_handle, cx);
                                self.push_toast(format!("Connected to {name}"));
                            }
                            Err(err) => self.push_toast(format!("Connect failed ({name}): {err}")),
                        }
                        self.core.set_overlay(OverlayKind::None);
                        self.spotlight_field.clear();
                    } else {
                        self.push_toast("No matching hosts for Spotlight query");
                    }
                    cx.notify();
                }
                _ => {
                    let clip = cx.read_from_clipboard().and_then(|item| item.text());
                    if self.spotlight_field.handle_key(ks, clip) {
                        cx.notify();
                    }
                }
            }
            return;
        }

        // 3. Fleet Search input routing
        if self.core.mode == WorkspaceMode::Fleet && self.fleet_search_focused {
            if ks.key == "escape" {
                self.fleet_search_focused = false;
                cx.notify();
            } else {
                let clip = cx.read_from_clipboard().and_then(|item| item.text());
                if self.fleet_search_field.handle_key(ks, clip) {
                    cx.notify();
                }
            }
            return;
        }

        // 4. Active Terminal PTY input routing
        if self.core.overlay == OverlayKind::None
            && matches!(self.core.mode, WorkspaceMode::Focus | WorkspaceMode::Canvas)
            && let Some(bytes) = keystroke_to_terminal_bytes(ks)
        {
            self.term_selection = None;
            if self.core.send_input_active(&bytes) > 0 {
                cx.notify();
            }
        }
    }

    fn render_host_rail(&self, tokens: &PaletteTokens, cx: &mut Context<Self>) -> AnyElement {
        let hover_wash = tokens.hover_wash();
        let active_sessions = self.core.sessions.list_sessions();
        let active_session_id = self.core.active_session_id();
        let fleet = &self.core.fleet;

        let mut list = div()
            .id("host-rail-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .px(px(8.0))
            .py(px(6.0))
            .gap(px(2.0))
            .overflow_y_scroll();

        if fleet.is_empty() {
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .p(px(14.0))
                    .mt(px(8.0))
                    .gap(px(10.0))
                    .rounded(px(8.0))
                    .bg(tokens.bg_base)
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .child(icon("server", 18.0, tokens.text_muted))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(tokens.text_secondary)
                            .child("No saved hosts yet"),
                    )
                    .child(
                        primary_cta_button(
                            "rail-add-first-host",
                            "Add your first SSH host",
                            tokens,
                        )
                        .w_full()
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.open_add_host_modal();
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
            );
        } else {
            for (idx, item) in fleet.iter().enumerate() {
                let host_id = item.id;
                let host_name = item.name.clone();
                let matching_session = active_sessions.iter().find(|s| s.host_uri == item.host_uri);
                let is_connected = matching_session.is_some();
                let is_focused = matching_session.is_some_and(|s| Some(s.id) == active_session_id);
                let dot_color = if is_connected {
                    tokens.status_ok
                } else if item.online {
                    tokens.accent_sage
                } else {
                    tokens.text_muted
                };
                let pqc_tag = item.pqc.short_tag();
                let pqc_color = if item.pqc.is_pq() {
                    tokens.status_ok
                } else if pqc_tag == "CL" {
                    tokens.ai_amber
                } else {
                    tokens.text_muted
                };

                list = list.child(
                    div()
                        .id(("rail-host-row", idx))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px(px(8.0))
                        .py(px(6.0))
                        .gap(px(6.0))
                        .rounded(px(6.0))
                        .bg(if is_focused {
                            tokens.bg_elevated
                        } else {
                            tokens.tint(tokens.text_primary, 0.0)
                        })
                        .border_1()
                        .border_color(if is_focused {
                            tokens.border_strong
                        } else {
                            tokens.tint(tokens.text_primary, 0.0)
                        })
                        .cursor_pointer()
                        .hover(move |s| if is_focused { s } else { s.bg(hover_wash) })
                        .on_click(cx.listener(move |this, _ev, window, cx| {
                            match this.core.connect_fleet_item(host_id) {
                                Ok(_) => {
                                    window.focus(&this.focus_handle, cx);
                                    this.push_toast(format!("Connected to {host_name}"));
                                }
                                Err(err) => {
                                    this.push_toast(format!("Connect failed ({host_name}): {err}"));
                                }
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(7.0))
                                .min_w_0()
                                .flex_1()
                                .child(status_dot(dot_color, 5.5))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .min_w_0()
                                        .flex_1()
                                        .child(
                                            div()
                                                .font_family(FONT_MONO)
                                                .text_size(px(11.5))
                                                .font_weight(if is_focused {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::MEDIUM
                                                })
                                                .text_color(if is_focused {
                                                    tokens.text_primary
                                                } else {
                                                    tokens.text_secondary
                                                })
                                                .truncate()
                                                .child(item.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .font_family(FONT_MONO)
                                                .text_size(px(9.5))
                                                .text_color(tokens.text_muted)
                                                .truncate()
                                                .child(item.host_uri.clone()),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(9.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pqc_color)
                                .flex_shrink_0()
                                .child(pqc_tag),
                        ),
                );
            }
        }

        div()
            .flex()
            .flex_col()
            .w(px(236.0))
            .h_full()
            .flex_shrink_0()
            .bg(tokens.bg_surface)
            .border_r_1()
            .border_color(tokens.border_subtle)
            .child(
                // Rail header: HOSTS eyebrow + count + add-host icon button
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .h(px(34.0))
                    .px(px(10.0))
                    .border_b_1()
                    .border_color(tokens.border_subtle)
                    .flex_shrink_0()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(section_eyebrow("HOSTS", tokens))
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.0))
                                    .text_color(tokens.text_muted)
                                    .child(format!("{}", fleet.len())),
                            ),
                    )
                    .child(
                        icon_button("rail-add-host-btn", "plus", tokens.text_secondary, tokens)
                            .on_click(cx.listener(|this, _ev, window, cx| {
                                this.open_add_host_modal();
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                // Quick filter trigger opening Spotlight
                div()
                    .px(px(8.0))
                    .pt(px(8.0))
                    .pb(px(2.0))
                    .flex_shrink_0()
                    .child(
                        div()
                            .id("rail-quick-filter")
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .h(px(26.0))
                            .px(px(8.0))
                            .rounded(px(6.0))
                            .bg(tokens.bg_base)
                            .border_1()
                            .border_color(tokens.border_subtle)
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_wash))
                            .on_click(cx.listener(|this, _ev, window, cx| {
                                this.add_host_open = false;
                                this.toggle_overlay(OverlayKind::Spotlight);
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(icon("search", 12.0, tokens.text_muted))
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(tokens.text_muted)
                                            .child("Filter hosts..."),
                                    ),
                            )
                            .child(key_cap("^K", tokens)),
                    ),
            )
            .child(list)
            .child(
                // Pinned bottom Local Shell action
                div()
                    .flex()
                    .flex_col()
                    .p(px(8.0))
                    .gap(px(4.0))
                    .border_t_1()
                    .border_color(tokens.border_subtle)
                    .flex_shrink_0()
                    .child(
                        div()
                            .id("rail-local-shell-btn")
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .h(px(28.0))
                            .px(px(8.0))
                            .rounded(px(6.0))
                            .bg(tokens.bg_base)
                            .border_1()
                            .border_color(tokens.border_subtle)
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_wash))
                            .on_click(cx.listener(|this, _ev, window, cx| {
                                match this.core.spawn_local_shell("shell") {
                                    Ok(_) => window.focus(&this.focus_handle, cx),
                                    Err(err) => {
                                        this.push_toast(format!("Failed to open shell: {err}"));
                                    }
                                }
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(icon("terminal", 12.5, tokens.accent_sage))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(tokens.text_primary)
                                            .child("Local Shell"),
                                    ),
                            )
                            .child(key_cap("^T", tokens)),
                    ),
            )
            .into_any_element()
    }

    fn render_diagnosis_card(
        &self,
        tokens: &PaletteTokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let diag = self.last_diagnosis.as_ref()?;
        let mut card = div()
            .id("workspace-diagnosis-card")
            .absolute()
            .bottom(px(36.0))
            .right(px(16.0))
            .w(px(400.0))
            .flex()
            .flex_col()
            .p(px(14.0))
            .gap(px(8.0))
            .rounded(px(12.0))
            .bg(tokens.bg_elevated)
            .border_1()
            .border_color(tokens.tint(tokens.ai_amber, 0.42))
            .shadow(shadow_island())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(section_eyebrow("AI ERROR DIAGNOSIS", tokens))
                            .child(risk_badge(&diag.risk_level, tokens)),
                    )
                    .child(
                        ghost_button(
                            "diagnosis-dismiss-btn",
                            "Dismiss",
                            tokens.text_secondary,
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.last_diagnosis = None;
                            cx.notify();
                        })),
                    ),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens.text_primary)
                    .child(diag.root_cause.clone()),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(tokens.text_secondary)
                    .child(diag.explanation.clone()),
            );

        if let Some(ref fix) = diag.suggested_fix {
            card = card.child(
                div()
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .bg(tokens.bg_base)
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .font_family(FONT_MONO)
                    .text_size(px(10.5))
                    .text_color(tokens.text_primary)
                    .child(fix.clone()),
            );
        }

        card = card.child(div().flex().flex_row().items_center().child(pill_chip(
            format!("{} secrets redacted", diag.redactions_applied),
            tokens.status_ok,
            tokens,
        )));

        Some(card.into_any_element())
    }

    fn render_stage(&self, tokens: &PaletteTokens, cx: &mut Context<Self>) -> AnyElement {
        match self.core.mode {
            WorkspaceMode::Canvas => render_mission_control(self, tokens, cx),
            WorkspaceMode::Focus => render_terminal_focus(self, tokens, cx),
            WorkspaceMode::Fleet => render_fleet(self, tokens, cx),
            WorkspaceMode::Files => render_files(self, tokens, cx),
            WorkspaceMode::Trust => render_trust(self, tokens, cx),
            WorkspaceMode::AiJail => render_ai_jail(self, tokens, cx),
            WorkspaceMode::Replay => render_replay(self, tokens, cx),
            WorkspaceMode::Settings => render_settings(self, tokens, cx),
        }
    }

    fn render_toast(&self, tokens: &PaletteTokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        let msg = self.last_toast.clone()?;
        Some(
            div()
                .id("workspace-toast")
                .absolute()
                .top(px(50.0))
                .right(px(16.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(9.0))
                .bg(tokens.bg_elevated)
                .border_1()
                .border_color(tokens.tint(tokens.accent_sage, 0.42))
                .shadow(shadow_island())
                .cursor_pointer()
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.last_toast = None;
                    cx.notify();
                }))
                .child(status_dot(tokens.accent_sage, 6.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(tokens.text_primary)
                        .child(msg),
                )
                .into_any_element(),
        )
    }
}

impl Render for BsshWorkspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = PaletteTokens::from_palette(self.core.palette());
        let show_rail = self.sidebar_open
            && matches!(self.core.mode, WorkspaceMode::Focus | WorkspaceMode::Canvas);

        let mut body = div()
            .flex()
            .flex_row()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden();

        if show_rail {
            body = body.child(self.render_host_rail(&tokens, cx));
        }

        body = body.child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .child(self.render_stage(&tokens, cx)),
        );

        let mut root = div()
            .id("bssh-workspace-root")
            .track_focus(&self.focus_handle)
            .key_context("BsshWorkspace")
            .on_action(cx.listener(|this, _: &ToggleSpotlight, window, cx| {
                this.add_host_open = false;
                this.fleet_search_focused = false;
                this.toggle_overlay(OverlayKind::Spotlight);
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _window, cx| {
                this.sidebar_open = !this.sidebar_open;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &NewLocalShell, window, cx| {
                match this.core.spawn_local_shell("shell") {
                    Ok(_) => {
                        this.core.set_overlay(OverlayKind::None);
                        this.add_host_open = false;
                        window.focus(&this.focus_handle, cx);
                    }
                    Err(err) => this.push_toast(format!("Failed to open shell: {err}")),
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &CloseActiveSession, window, cx| {
                if let Some(sid) = this.core.active_session_id() {
                    this.core.close_session_and_refocus(sid);
                    if this
                        .term_selection
                        .is_some_and(|(sel_sid, _, _)| sel_sid == sid)
                    {
                        this.term_selection = None;
                    }
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &CopyTerminalSelection, _window, cx| {
                if let Some((sid, start, end)) = this.term_selection {
                    let text = this.core.sessions.extract_text(sid, start, end);
                    if !text.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        this.push_toast("Copied terminal selection");
                        cx.notify();
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &PasteToTerminal, _window, cx| {
                if let Some(item) = cx.read_from_clipboard()
                    && let Some(text) = item.text()
                    && !text.is_empty()
                {
                    if this.add_host_open {
                        let idx = this.add_host_active_field.min(5);
                        paste_into_field(&mut this.add_host_fields[idx], text);
                        cx.notify();
                    } else if this.core.overlay == OverlayKind::Spotlight {
                        paste_into_field(&mut this.spotlight_field, text);
                        cx.notify();
                    } else if this.core.mode == WorkspaceMode::Fleet && this.fleet_search_focused {
                        paste_into_field(&mut this.fleet_search_field, text);
                        cx.notify();
                    } else if this.core.overlay == OverlayKind::None
                        && matches!(this.core.mode, WorkspaceMode::Focus | WorkspaceMode::Canvas)
                    {
                        this.term_selection = None;
                        let _ = this.core.send_input_active(text.as_bytes());
                        cx.notify();
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &CloseOverlay, _window, cx| {
                let dismissed_ui = this.add_host_open
                    || this.core.overlay != OverlayKind::None
                    || this.fleet_search_focused
                    || this.last_toast.is_some()
                    || this.last_diagnosis.is_some();
                if this.add_host_open {
                    this.add_host_open = false;
                } else if this.core.overlay != OverlayKind::None {
                    this.core.set_overlay(OverlayKind::None);
                } else if this.fleet_search_focused {
                    this.fleet_search_focused = false;
                } else {
                    this.last_toast = None;
                    this.last_diagnosis = None;
                }
                if !dismissed_ui
                    && matches!(this.core.mode, WorkspaceMode::Canvas | WorkspaceMode::Focus)
                {
                    let _ = this.core.send_input_active(b"\x1b");
                }
                cx.notify();
            }))
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_action(cx.listener(|this, _: &ModeFocus, window, cx| {
                this.core.set_mode(WorkspaceMode::Focus);
                this.core.set_overlay(OverlayKind::None);
                this.add_host_open = false;
                this.fleet_search_focused = false;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeCanvas, window, cx| {
                this.core.set_mode(WorkspaceMode::Canvas);
                this.core.set_overlay(OverlayKind::None);
                this.add_host_open = false;
                this.fleet_search_focused = false;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeFleet, window, cx| {
                this.core.set_mode(WorkspaceMode::Fleet);
                this.core.set_overlay(OverlayKind::None);
                this.add_host_open = false;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeFiles, window, cx| {
                this.core.set_mode(WorkspaceMode::Files);
                this.core.set_overlay(OverlayKind::None);
                this.add_host_open = false;
                this.fleet_search_focused = false;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeTrust, window, cx| {
                this.core.set_mode(WorkspaceMode::Trust);
                this.core.set_overlay(OverlayKind::None);
                this.add_host_open = false;
                this.fleet_search_focused = false;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeAiJail, window, cx| {
                this.core.set_mode(WorkspaceMode::AiJail);
                this.core.set_overlay(OverlayKind::None);
                this.add_host_open = false;
                this.fleet_search_focused = false;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeReplay, window, cx| {
                this.core.set_mode(WorkspaceMode::Replay);
                this.core.set_overlay(OverlayKind::None);
                this.add_host_open = false;
                this.fleet_search_focused = false;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeSettings, window, cx| {
                this.core.set_mode(WorkspaceMode::Settings);
                this.core.set_overlay(OverlayKind::None);
                this.add_host_open = false;
                this.fleet_search_focused = false;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .bg(tokens.bg_base)
            .font_family(FONT_UI)
            .text_color(tokens.text_primary)
            .child(render_top_bar(self, &tokens, cx))
            .child(body)
            .child(render_dock(self, &tokens, cx));

        if let Some(overlay) = render_active_overlay(self, &tokens, cx) {
            root = root.child(overlay);
        }

        if self.add_host_open {
            root = root.child(render_add_host_modal(self, &tokens, cx));
        }

        if let Some(diag_card) = self.render_diagnosis_card(&tokens, cx) {
            root = root.child(diag_card);
        }

        if let Some(toast) = self.render_toast(&tokens, cx) {
            root = root.child(toast);
        }

        root
    }
}

fn default_add_host_fields() -> [TextFieldState; 6] {
    [
        TextFieldState::new("prod-api-01"),
        TextFieldState::new("10.0.1.42 or host.example.com"),
        TextFieldState::new("ubuntu"),
        TextFieldState::with_value("22", "22"),
        TextFieldState::new("ops@bastion.example.com"),
        TextFieldState::new("prod, eu-west, postgres"),
    ]
}

fn paste_into_field(field: &mut TextFieldState, text: String) {
    let ks = Keystroke {
        modifiers: Modifiers {
            control: true,
            ..Modifiers::default()
        },
        key: "v".to_string(),
        key_char: None,
    };
    let _ = field.handle_key(&ks, Some(text));
}

fn keystroke_to_terminal_bytes(ks: &Keystroke) -> Option<Vec<u8>> {
    if ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.shift {
        let key = ks.key.as_str();
        if key.len() == 1 {
            let b = key.as_bytes()[0].to_ascii_lowercase();
            if b.is_ascii_lowercase() {
                return Some(vec![b - b'a' + 1]);
            }
        }
        return match key {
            "[" => Some(vec![0x1b]),
            "\\" => Some(vec![0x1c]),
            "]" => Some(vec![0x1d]),
            "^" => Some(vec![0x1e]),
            "_" => Some(vec![0x1f]),
            "space" | "@" => Some(vec![0x00]),
            _ => None,
        };
    }

    if ks.modifiers.control {
        return None;
    }

    match ks.key.as_str() {
        "enter" => Some(b"\r".to_vec()),
        "backspace" => Some(vec![0x7f]),
        "tab" if ks.modifiers.shift => Some(b"\x1b[Z".to_vec()),
        "tab" => Some(b"\t".to_vec()),
        "up" => Some(b"\x1b[A".to_vec()),
        "down" => Some(b"\x1b[B".to_vec()),
        "right" => Some(b"\x1b[C".to_vec()),
        "left" => Some(b"\x1b[D".to_vec()),
        "home" => Some(b"\x1b[H".to_vec()),
        "end" => Some(b"\x1b[F".to_vec()),
        "pageup" => Some(b"\x1b[5~".to_vec()),
        "pagedown" => Some(b"\x1b[6~".to_vec()),
        "insert" => Some(b"\x1b[2~".to_vec()),
        "delete" => Some(b"\x1b[3~".to_vec()),
        "escape" => Some(vec![0x1b]),
        "space" => Some(b" ".to_vec()),
        _ if ks.modifiers.alt => {
            let ch = ks.key_char.as_deref().unwrap_or(ks.key.as_str());
            if ch.len() == 1 && ch.chars().all(|c| !c.is_control()) {
                let mut out = vec![0x1b];
                out.extend_from_slice(ch.as_bytes());
                Some(out)
            } else {
                None
            }
        }
        _ => {
            let ch = ks.key_char.as_deref()?;
            if !ch.is_empty() && ch.chars().all(|c| !c.is_control()) {
                Some(ch.as_bytes().to_vec())
            } else {
                None
            }
        }
    }
}
