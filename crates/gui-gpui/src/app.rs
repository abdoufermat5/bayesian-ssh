//! Root `BsshWorkspace` GPUI view, keyboard routing, and Spatial Canvas workstation shell.

use std::collections::HashMap;
use std::path::PathBuf;
use std::pin::pin;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use futures_util::future::select;
use tokio::sync::Notify;

use bayesian_ssh::services::ai::synthesis::{
    CommandSynthRequest, ErrorDiagnosisResult, LlmBackend,
};
use bssh_gui_core::app_core::AppCore;
use bssh_gui_core::events::{CoreEvent, OverlayKind, ToastLevel, WorkspaceMode};
use bssh_gui_core::terminal::TerminalSessionSummary;
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, DevicePixels, FocusHandle, FontWeight,
    ImageSource, KeyBinding, KeyDownEvent, Keystroke, Modifiers, MouseButton, MouseMoveEvent,
    ObjectFit, RenderImage, SvgSize, Task, Window, WindowHandle, actions, div, img, prelude::*, px,
    size,
};
use uuid::Uuid;

use crate::components::badges::{ghost_button, pill_chip, risk_badge, section_eyebrow};
use crate::components::dock::{DOCK_COLLAPSED_RESERVE_PX, render_dock};
use crate::components::motion::MotionState;
use crate::components::overlays::{render_active_overlay, render_add_host_modal};
use crate::components::resize_handle::{ActiveResize, LayoutSplits, ResizeAxis};
use crate::components::text_input::TextFieldState;
use crate::components::toast::{ToastStack, render_toast_stack};
use crate::components::top_bar::render_top_bar;
use crate::components::window_chrome::{client_window_options, render_window_resize_edges};
use crate::components::workspace_switcher::render_workspace_switcher;
use crate::theme_bridge::{FONT_MONO, FONT_UI, PaletteTokens, PqcPolicy, shadow_island};
use crate::views::ai_jail::render_ai_jail;
use crate::views::detached_terminal::DetachedTerminalWindow;
use crate::views::files::render_files;
use crate::views::fleet::render_fleet;
use crate::views::mission_control::render_mission_control;
use crate::views::onboarding::render_onboarding;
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
        DetachActiveSession,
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
        KeyBinding::new("ctrl-shift-d", DetachActiveSession, Some("BsshWorkspace")),
        KeyBinding::new("cmd-shift-d", DetachActiveSession, Some("BsshWorkspace")),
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
    pub dock_hovered: bool,
    pub motion: MotionState,
    pub workspace_switcher_open: bool,
    pub pending_workspace_switch: Option<(String, bool)>,
    pub new_workspace_field: TextFieldState,
    pub new_workspace_focused: bool,
    pub onboarding_open: bool,
    pub onboarding_step: usize,
    pub onboarding_workspace_field: TextFieldState,
    pub onboarding_ws_focused: bool,
    pub onboarding_ssh_preview: (PathBuf, usize),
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
    pub hovered_topology_node: Option<String>,
    pub splits: LayoutSplits,
    pub active_resize: Option<ActiveResize>,
    pub last_viewport_width: f32,
    pub selected_ai_index: usize,
    pub ai_jail_tab: usize,
    pub ai_sandbox_field: TextFieldState,
    pub ai_sandbox_focused: bool,
    pub ai_intent_field: TextFieldState,
    pub ai_intent_focused: bool,
    pub ai_synth_applied_rev: u64,
    pub ai_install_guard: bool,
    pub llm_provider_kind: usize,
    pub llm_fields: [TextFieldState; 3],
    pub llm_active_field: Option<usize>,
    pub selected_replay_index: usize,
    pub replay_progress: f32,
    pub replay_playing: bool,
    pub pqc_policy: PqcPolicy,
    pub toasts: ToastStack,
    pub last_diagnosis: Option<ErrorDiagnosisResult>,
    pub term_selection: Option<TermSelection>,
    pub selecting_terminal: Option<(Uuid, (usize, usize))>,
    pub detached_windows: HashMap<Uuid, WindowHandle<DetachedTerminalWindow>>,
    aurora_bg: Option<Arc<RenderImage>>,
    pub animation_wake: Arc<AtomicBool>,
    animation_notify: Arc<Notify>,
    _event_loop_task: Task<()>,
}

impl BsshWorkspace {
    /// Bootstraps the workspace from `AppCore::bootstrap()` and focuses the root key context.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let t_new = std::time::Instant::now();
        let mut core = AppCore::bootstrap();
        let mut rx = core.bus.subscribe();
        // Ensure the user can type immediately in a live local shell on launch,
        // landing directly on the Penpot 02.A Spatial Canvas (Mission Control).
        if core.sessions.list_sessions().is_empty() {
            let _ = core.spawn_local_shell("shell");
        }
        core.set_mode(WorkspaceMode::Canvas);
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let animation_wake = Arc::new(AtomicBool::new(true));
        let loop_wake = Arc::clone(&animation_wake);
        let animation_notify = Arc::new(Notify::new());
        let loop_notify = Arc::clone(&animation_notify);

        let _event_loop_task = cx.spawn(async move |this, cx| {
            let mut last_event_paint = Instant::now() - Duration::from_secs(1);
            let handle_event =
                |ev: CoreEvent,
                 needs_repaint: &mut bool,
                 toast_updates: &mut Vec<(ToastLevel, String)>| match ev {
                    CoreEvent::SessionOutput { .. }
                    | CoreEvent::CommandFinished { .. }
                    | CoreEvent::ThemeChanged(_)
                    | CoreEvent::ModeChanged(_)
                    | CoreEvent::PairOpsUpdated
                    | CoreEvent::AiControlUpdated
                    | CoreEvent::BroadcastDivergence { .. } => {
                        *needs_repaint = true;
                    }
                    CoreEvent::SessionExited { exit_code, .. } => {
                        *needs_repaint = true;
                        let (level, msg) = match exit_code {
                            Some(0) => (
                                ToastLevel::Info,
                                "Shell session closed: exited cleanly (0)".to_string(),
                            ),
                            Some(code) => (
                                ToastLevel::Warning,
                                format!("Shell session exited: status {code}"),
                            ),
                            None => (ToastLevel::Warning, "Shell session exited".to_string()),
                        };
                        toast_updates.push((level, msg));
                    }
                    CoreEvent::Toast { level, message } => {
                        *needs_repaint = true;
                        toast_updates.push((level, message));
                    }
                };

            loop {
                let mut needs_repaint = false;
                let mut toast_updates: Vec<(ToastLevel, String)> = Vec::new();

                if loop_wake.load(Ordering::Acquire) {
                    // Active animation/toast: pace frames at 60fps while also coalescing events.
                    cx.background_executor()
                        .timer(Duration::from_millis(16))
                        .await;
                } else {
                    // Completely idle: sleep asynchronously until either a CoreEvent arrives
                    // or wake_animations() fires — zero timers, zero idle CPU wakeups.
                    let notified = loop_notify.notified();
                    let mut notified = pin!(notified);
                    notified.as_mut().enable();
                    if !loop_wake.load(Ordering::Acquire) {
                        let recv_fut = pin!(rx.recv());
                        match select(recv_fut, notified).await {
                            futures_util::future::Either::Left((res, _)) => match res {
                                Ok(ev) => handle_event(ev, &mut needs_repaint, &mut toast_updates),
                                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                                    needs_repaint = true;
                                }
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                            },
                            futures_util::future::Either::Right(((), _)) => {}
                        }
                        // Pace continuous high-throughput PTY bursts to ~120fps max so fast
                        // output coalesces without starving the UI thread.
                        let elapsed = last_event_paint.elapsed();
                        if needs_repaint && elapsed < Duration::from_millis(8) {
                            cx.background_executor()
                                .timer(Duration::from_millis(8) - elapsed)
                                .await;
                        }
                    }
                }

                // Drain any additional events queued during sleep or burst.
                loop {
                    match rx.try_recv() {
                        Ok(ev) => handle_event(ev, &mut needs_repaint, &mut toast_updates),
                        Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {
                            needs_repaint = true;
                        }
                        Err(tokio::sync::broadcast::error::TryRecvError::Empty) => break,
                        Err(tokio::sync::broadcast::error::TryRecvError::Closed) => return,
                    }
                }

                let ui_animating = loop_wake.load(Ordering::Acquire);
                if !needs_repaint && toast_updates.is_empty() && !ui_animating {
                    if this.upgrade().is_none() {
                        return;
                    }
                    continue;
                }
                let ok = this
                    .update(cx, |ws, cx| {
                        let mut dirty = needs_repaint;
                        let synth_state = ws.core.ai_control.synthesis_state();
                        if synth_state.latest_diagnosis != ws.last_diagnosis
                            && synth_state.latest_diagnosis.is_some()
                        {
                            ws.last_diagnosis = synth_state.latest_diagnosis;
                            dirty = true;
                        }
                        if synth_state.synth_revision > ws.ai_synth_applied_rev
                            && let Some(res) = synth_state.latest_synth
                        {
                            ws.ai_sandbox_field.set_value(res.command);
                            ws.ai_synth_applied_rev = synth_state.synth_revision;
                            dirty = true;
                        }
                        for (level, msg) in toast_updates.drain(..) {
                            ws.toasts.push(level, msg);
                            dirty = true;
                        }
                        if ws.toasts.tick() {
                            dirty = true;
                        }
                        ws.motion
                            .dock_expand
                            .set_target(if ws.dock_hovered { 1.0 } else { 0.0 });
                        if ws.motion.tick(ws.core.effects.reduced_motion) {
                            dirty = true;
                        }
                        let still_active = !ws.toasts.is_empty() || !ws.motion.is_idle();
                        ws.animation_wake.store(still_active, Ordering::Release);
                        if dirty {
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !ok {
                    return;
                }
                if needs_repaint {
                    last_event_paint = Instant::now();
                }
            }
        });

        let onboarding_open = core.should_show_onboarding();
        let t_ssh_cfg = std::time::Instant::now();
        let onboarding_ssh_preview = core.ssh_config_preview();
        let ssh_cfg_ms = t_ssh_cfg.elapsed().as_secs_f64() * 1000.0;
        tracing::debug!(
            target: "bssh_perf",
            total_ms = format_args!("{:.2}", t_new.elapsed().as_secs_f64() * 1000.0),
            ssh_config_preview_ms = format_args!("{ssh_cfg_ms:.2}"),
            "BsshWorkspace::new"
        );
        let active_ws_name = core.active_workspace.clone();
        let (llm_provider_kind, llm_fields) =
            llm_form_from_backend(core.ai_control.llm_backend.as_ref());

        // Pre-rasterize the soft ambient aurora radial gradient at 180x112 (~257x fewer pixels
        // than GPUI's default 2x 1440x900 = 2880x1800 SVG rasterization); GPU bilinearly upscales it.
        let t_aurora = Instant::now();
        let aurora_bg = cx
            .asset_source()
            .load("bg/aurora.svg")
            .ok()
            .flatten()
            .and_then(|bytes| {
                let renderer = cx.svg_renderer();
                let parsed = renderer.parse_svg(&bytes).ok()?;
                renderer
                    .render_parsed(
                        &parsed,
                        SvgSize::ExactSize(size(DevicePixels(180), DevicePixels(112))),
                    )
                    .ok()
            });
        tracing::debug!(
            target: "bssh_perf",
            aurora_ms = format_args!("{:.2}", t_aurora.elapsed().as_secs_f64() * 1000.0),
            cached = aurora_bg.is_some(),
            "BsshWorkspace::aurora_preraster"
        );

        Self {
            core,
            focus_handle,
            sidebar_open: true,
            dock_hovered: false,
            motion: MotionState::new(),
            workspace_switcher_open: false,
            pending_workspace_switch: None,
            new_workspace_field: TextFieldState::new("New workspace (e.g. prod-eu)..."),
            new_workspace_focused: false,
            onboarding_open,
            onboarding_step: 0,
            onboarding_workspace_field: TextFieldState::with_value(
                active_ws_name,
                "default or prod-eu-west",
            ),
            onboarding_ws_focused: false,
            onboarding_ssh_preview,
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
            hovered_topology_node: None,
            splits: LayoutSplits::default(),
            active_resize: None,
            last_viewport_width: 1440.0,
            selected_ai_index: 0,
            ai_jail_tab: 0,
            ai_sandbox_field: TextFieldState::with_value(
                "Test a shell command (e.g. sudo systemctl restart nginx)...",
                "systemctl status nginx",
            ),
            ai_sandbox_focused: false,
            ai_intent_field: TextFieldState::new(
                "Describe a command in plain language (e.g. show listening TCP ports)...",
            ),
            ai_intent_focused: false,
            ai_synth_applied_rev: 0,
            ai_install_guard: true,
            llm_provider_kind,
            llm_fields,
            llm_active_field: None,
            selected_replay_index: 0,
            replay_progress: 0.58,
            replay_playing: false,
            pqc_policy: PqcPolicy::Prefer,
            toasts: ToastStack::new(),
            last_diagnosis: None,
            term_selection: None,
            selecting_terminal: None,
            detached_windows: HashMap::new(),
            aurora_bg,
            animation_wake,
            animation_notify,
            _event_loop_task,
        }
    }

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

    /// Toggles the top-left Workspace Switcher popover with smooth fade/slide motion.
    pub fn toggle_workspace_switcher(&mut self) {
        if self.workspace_switcher_open {
            self.close_workspace_switcher();
        } else {
            self.core.refresh_workspaces();
            self.core.set_overlay(OverlayKind::None);
            self.add_host_open = false;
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
                self.selected_topology_node = None;
                self.hovered_topology_node = None;
                self.selected_ai_index = 0;
                self.ai_sandbox_focused = false;
                self.ai_intent_focused = false;
                self.llm_active_field = None;
                self.sync_llm_form_from_core();
                self.selected_replay_index = 0;
                self.replay_playing = false;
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

    /// Resets the Add Connection form, opens the modal, and focuses field 0 (Name).
    pub fn open_add_host_modal(&mut self) {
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
                    let clip = clipboard_for_paste(ks, cx);
                    if self.add_host_fields[idx].handle_key(ks, clip) {
                        cx.notify();
                    }
                }
            }
            return;
        }

        // 1b. Workspace Switcher new-workspace input routing
        if self.workspace_switcher_open {
            match ks.key.as_str() {
                "escape" => {
                    self.close_workspace_switcher();
                    cx.notify();
                }
                "enter" if self.new_workspace_focused => {
                    self.submit_create_workspace();
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                }
                _ if self.new_workspace_focused => {
                    let clip = clipboard_for_paste(ks, cx);
                    if self.new_workspace_field.handle_key(ks, clip) {
                        cx.notify();
                    }
                }
                _ => {}
            }
            return;
        }

        // 1c. Onboarding Studio keyboard routing
        if self.onboarding_open {
            match ks.key.as_str() {
                "escape" => {
                    self.complete_onboarding();
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                }
                "enter" if self.onboarding_ws_focused && self.onboarding_step == 0 => {
                    self.apply_onboarding_workspace_if_changed();
                    self.set_onboarding_step(1);
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                }
                _ if self.onboarding_ws_focused && self.onboarding_step == 0 => {
                    let clip = clipboard_for_paste(ks, cx);
                    if self.onboarding_workspace_field.handle_key(ks, clip) {
                        cx.notify();
                    }
                }
                _ => {}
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
                    let clip = clipboard_for_paste(ks, cx);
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
                let clip = clipboard_for_paste(ks, cx);
                if self.fleet_search_field.handle_key(ks, clip) {
                    cx.notify();
                }
            }
            return;
        }

        // 3b. AI Jail Sandbox Tester & NL Command Synthesizer input routing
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
                return;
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
                return;
            }
        }

        // 3c. Settings AI Provider input routing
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

    fn render_diagnosis_card(
        &self,
        tokens: &PaletteTokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let diag = self.last_diagnosis.as_ref()?;
        let mut card = div()
            .id("workspace-diagnosis-card")
            .occlude()
            .absolute()
            .bottom(px(46.0))
            .left(px(20.0))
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
                            .child(risk_badge(&diag.risk_level, tokens))
                            .when(
                                self.core.ai_control.synthesis_state().diagnosis_busy,
                                |el| el.child(pill_chip("LLM analyzing…", tokens.ai_amber, tokens)),
                            ),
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
                            this.core.ai_control.clear_diagnosis();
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
            let fix_cmd = extract_inline_command(fix);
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
            card = card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(pill_chip(
                        format!("{} secrets redacted", diag.redactions_applied),
                        tokens.status_ok,
                        tokens,
                    ))
                    .child(
                        ghost_button(
                            "diagnosis-prefill-fix",
                            "Pre-fill Fix",
                            tokens.ai_amber,
                            tokens,
                        )
                        .on_click(cx.listener(
                            move |this, _ev, window, cx| {
                                if this.core.prefill_command_safe(&fix_cmd) {
                                    this.last_diagnosis = None;
                                    this.core.ai_control.clear_diagnosis();
                                    this.push_toast("Pre-filled suggested fix (not auto-executed)");
                                    window.focus(&this.focus_handle, cx);
                                } else {
                                    this.push_toast_with_level(
                                        ToastLevel::Warning,
                                        "No active terminal session to pre-fill",
                                    );
                                }
                                cx.notify();
                            },
                        )),
                    ),
            );
        } else {
            card = card.child(div().flex().flex_row().items_center().child(pill_chip(
                format!("{} secrets redacted", diag.redactions_applied),
                tokens.status_ok,
                tokens,
            )));
        }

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
}

impl Render for BsshWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t_render = std::time::Instant::now();
        let viewport_w = window.viewport_size().width.as_f32();
        if viewport_w > 100.0 {
            self.last_viewport_width = viewport_w;
        }
        // Keep dock animation target and wakeup flag synchronized with any state mutation.
        let desired_dock = if self.dock_hovered { 1.0 } else { 0.0 };
        if (self.motion.dock_expand.target - desired_dock).abs() > f32::EPSILON {
            self.motion.dock_expand.set_target(desired_dock);
            self.wake_animations();
        }
        let tokens = PaletteTokens::from_palette(self.core.palette());

        let stage = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .w_full()
            .pb(px(DOCK_COLLAPSED_RESERVE_PX))
            .overflow_hidden()
            .child(self.render_stage(&tokens, cx));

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
            .on_action(cx.listener(|this, _: &ToggleSidebar, window, cx| {
                let next_mode = if matches!(this.core.mode, WorkspaceMode::Focus) {
                    WorkspaceMode::Canvas
                } else {
                    WorkspaceMode::Focus
                };
                this.core.set_mode(next_mode);
                this.core.set_overlay(OverlayKind::None);
                this.add_host_open = false;
                this.fleet_search_focused = false;
                this.dock_hovered = false;
                window.focus(&this.focus_handle, cx);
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
                    if let Some(handle) = this.detached_windows.remove(&sid) {
                        let _ = handle.update(cx, |_det, popout_window, _cx| {
                            popout_window.remove_window();
                        });
                    }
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
            .on_action(cx.listener(|this, _: &DetachActiveSession, window, cx| {
                if let Some(sid) = this.core.active_session_id() {
                    if this.is_session_detached(sid) {
                        this.reattach_session(sid, window, cx);
                    } else {
                        this.detach_session(sid, cx);
                    }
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
                    } else if this.workspace_switcher_open && this.new_workspace_focused {
                        paste_into_field(&mut this.new_workspace_field, text);
                        cx.notify();
                    } else if this.onboarding_open && this.onboarding_ws_focused {
                        paste_into_field(&mut this.onboarding_workspace_field, text);
                        cx.notify();
                    } else if this.core.overlay == OverlayKind::Spotlight {
                        paste_into_field(&mut this.spotlight_field, text);
                        cx.notify();
                    } else if this.core.mode == WorkspaceMode::Fleet && this.fleet_search_focused {
                        paste_into_field(&mut this.fleet_search_field, text);
                        cx.notify();
                    } else if this.core.mode == WorkspaceMode::AiJail
                        && this.ai_jail_tab == 2
                        && this.ai_intent_focused
                    {
                        paste_into_field(&mut this.ai_intent_field, text);
                        cx.notify();
                    } else if this.core.mode == WorkspaceMode::AiJail
                        && this.ai_jail_tab == 2
                        && this.ai_sandbox_focused
                    {
                        paste_into_field(&mut this.ai_sandbox_field, text);
                        cx.notify();
                    } else if this.core.mode == WorkspaceMode::Settings
                        && let Some(idx) = this.llm_active_field
                    {
                        paste_into_field(&mut this.llm_fields[idx.min(2)], text);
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
                    || this.workspace_switcher_open
                    || this.onboarding_open
                    || this.core.overlay != OverlayKind::None
                    || this.fleet_search_focused
                    || this.ai_sandbox_focused
                    || this.ai_intent_focused
                    || this.llm_active_field.is_some()
                    || !this.toasts.is_empty()
                    || this.last_diagnosis.is_some();
                if this.add_host_open {
                    this.add_host_open = false;
                } else if this.workspace_switcher_open {
                    this.close_workspace_switcher();
                } else if this.onboarding_open {
                    this.complete_onboarding();
                } else if this.core.overlay != OverlayKind::None {
                    this.core.set_overlay(OverlayKind::None);
                } else if this.fleet_search_focused {
                    this.fleet_search_focused = false;
                } else if this.ai_intent_focused {
                    this.ai_intent_focused = false;
                } else if this.ai_sandbox_focused {
                    this.ai_sandbox_focused = false;
                } else if this.llm_active_field.is_some() {
                    this.llm_active_field = None;
                } else {
                    this.toasts.clear();
                    this.last_diagnosis = None;
                    this.core.ai_control.clear_diagnosis();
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
                this.dock_hovered = false;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeCanvas, window, cx| {
                this.core.set_mode(WorkspaceMode::Canvas);
                this.core.set_overlay(OverlayKind::None);
                this.add_host_open = false;
                this.fleet_search_focused = false;
                this.dock_hovered = false;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeFleet, window, cx| {
                this.core.set_mode(WorkspaceMode::Fleet);
                this.core.set_overlay(OverlayKind::None);
                this.add_host_open = false;
                this.dock_hovered = false;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeFiles, window, cx| {
                this.core.set_mode(WorkspaceMode::Files);
                this.core.set_overlay(OverlayKind::None);
                this.add_host_open = false;
                this.fleet_search_focused = false;
                this.dock_hovered = false;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeTrust, window, cx| {
                this.core.refresh_local_ssh_keys();
                this.core.set_mode(WorkspaceMode::Trust);
                this.core.set_overlay(OverlayKind::None);
                this.add_host_open = false;
                this.fleet_search_focused = false;
                this.dock_hovered = false;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeAiJail, window, cx| {
                let ws_name = this.core.active_workspace.clone();
                this.core.ai_control.refresh_for_workspace(&ws_name);
                this.core.set_mode(WorkspaceMode::AiJail);
                this.core.set_overlay(OverlayKind::None);
                this.add_host_open = false;
                this.fleet_search_focused = false;
                this.ai_sandbox_focused = false;
                this.dock_hovered = false;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeReplay, window, cx| {
                this.core.set_mode(WorkspaceMode::Replay);
                this.core.set_overlay(OverlayKind::None);
                this.add_host_open = false;
                this.fleet_search_focused = false;
                this.dock_hovered = false;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeSettings, window, cx| {
                this.sync_llm_form_from_core();
                this.core.set_mode(WorkspaceMode::Settings);
                this.core.set_overlay(OverlayKind::None);
                this.add_host_open = false;
                this.fleet_search_focused = false;
                this.ai_sandbox_focused = false;
                this.ai_intent_focused = false;
                this.llm_active_field = None;
                this.dock_hovered = false;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .bg(tokens.bg_base)
            .border_1()
            .border_color(tokens.island_border())
            .font_family(FONT_UI)
            .text_color(tokens.text_primary)
            .when_some(self.active_resize, |el, drag| match drag.target.axis() {
                ResizeAxis::Horizontal => el.cursor_col_resize(),
                ResizeAxis::Vertical => el.cursor_row_resize(),
            })
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                let Some(drag) = this.active_resize else {
                    return;
                };
                if ev.pressed_button != Some(MouseButton::Left) {
                    this.active_resize = None;
                    cx.notify();
                    return;
                }
                this.splits
                    .apply_drag(drag, ev.position, window.viewport_size());
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev, _window, cx| {
                    if this.active_resize.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _ev, _window, cx| {
                    if this.active_resize.take().is_some() {
                        cx.notify();
                    }
                }),
            );

        if !tokens.is_light()
            && !self.core.effects.reduced_motion
            && let Some(aurora) = &self.aurora_bg
        {
            root = root.child(
                div().absolute().inset_0().overflow_hidden().child(
                    img(ImageSource::Render(Arc::clone(aurora)))
                        .size_full()
                        .object_fit(ObjectFit::Fill),
                ),
            );
        }

        root = root
            .child(render_top_bar(self, &tokens, cx))
            .child(stage)
            // Place Wayland/X11 CSD resize edges beneath floating dock & overlays so the
            // bottom-center Fitts's Law dock hover zone is never stolen by the 5px bottom edge.
            .children(render_window_resize_edges("main-win-resize"))
            .child(render_dock(self, &tokens, cx));

        if let Some(switcher) = render_workspace_switcher(self, &tokens, cx) {
            root = root.child(switcher);
        }

        if let Some(overlay) = render_active_overlay(self, &tokens, cx) {
            root = root.child(overlay);
        }

        if let Some(onboarding) = render_onboarding(self, &tokens, cx) {
            root = root.child(onboarding);
        }

        if self.add_host_open {
            root = root.child(render_add_host_modal(self, &tokens, cx));
        }

        if let Some(diag_card) = self.render_diagnosis_card(&tokens, cx) {
            root = root.child(diag_card);
        }

        if let Some(toast_stack) = render_toast_stack(self, &tokens, cx) {
            root = root.child(toast_stack);
        }

        tracing::debug!(
            target: "bssh_perf",
            render_ms = format_args!("{:.2}", t_render.elapsed().as_secs_f64() * 1000.0),
            mode = ?self.core.mode,
            "BsshWorkspace::render"
        );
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

/// Returns `true` only for explicit Ctrl/Cmd+V paste chords.
#[inline]
fn is_paste_keystroke(ks: &Keystroke) -> bool {
    (ks.modifiers.control || ks.modifiers.platform)
        && !ks.modifiers.alt
        && ks.key.eq_ignore_ascii_case("v")
}

/// Reads the system clipboard only on explicit Ctrl/Cmd+V paste chords, avoiding
/// a synchronous Wayland/X11 clipboard IPC round-trip on every normal keystroke.
#[inline]
fn clipboard_for_paste(ks: &Keystroke, cx: &Context<BsshWorkspace>) -> Option<String> {
    is_paste_keystroke(ks)
        .then(|| cx.read_from_clipboard().and_then(|item| item.text()))
        .flatten()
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

pub(crate) fn keystroke_to_terminal_bytes(ks: &Keystroke) -> Option<Vec<u8>> {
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

fn llm_form_from_backend(backend: Option<&LlmBackend>) -> (usize, [TextFieldState; 3]) {
    match backend {
        Some(LlmBackend::Ollama { endpoint, model }) => (
            1,
            [
                TextFieldState::with_value("http://127.0.0.1:11434", endpoint.clone()),
                TextFieldState::with_value("llama3.2", model.clone()),
                TextFieldState::new("Not used for local Ollama"),
            ],
        ),
        Some(LlmBackend::OpenAiCompatible {
            endpoint,
            model,
            api_key_env,
        }) => (
            2,
            [
                TextFieldState::with_value("https://api.openai.com", endpoint.clone()),
                TextFieldState::with_value("gpt-4o-mini", model.clone()),
                TextFieldState::with_value("OPENAI_API_KEY", api_key_env.clone()),
            ],
        ),
        Some(LlmBackend::Anthropic {
            endpoint,
            model,
            api_key_env,
        }) => (
            3,
            [
                TextFieldState::with_value("https://api.anthropic.com", endpoint.clone()),
                TextFieldState::with_value("claude-sonnet-4-20250514", model.clone()),
                TextFieldState::with_value("ANTHROPIC_API_KEY", api_key_env.clone()),
            ],
        ),
        _ => (
            0,
            [
                TextFieldState::with_value("http://127.0.0.1:11434", "http://127.0.0.1:11434"),
                TextFieldState::with_value("llama3.2", "llama3.2"),
                TextFieldState::with_value("OPENAI_API_KEY", "OPENAI_API_KEY"),
            ],
        ),
    }
}

/// Extracts the first backtick-quoted command from a prose suggestion if present,
/// otherwise returns the trimmed suggestion string directly.
fn extract_inline_command(fix: &str) -> String {
    if let Some(start) = fix.find('`')
        && let Some(end_rel) = fix[start + 1..].find('`')
    {
        let inner = fix[start + 1..start + 1 + end_rel].trim();
        if !inner.is_empty() {
            return inner.to_string();
        }
    }
    fix.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_guard_skips_regular_typing_and_matches_ctrl_or_cmd_v() {
        let regular_a = Keystroke {
            modifiers: Modifiers::default(),
            key: "a".to_string(),
            key_char: Some("a".to_string()),
        };
        assert!(!is_paste_keystroke(&regular_a));

        let regular_v = Keystroke {
            modifiers: Modifiers::default(),
            key: "v".to_string(),
            key_char: Some("v".to_string()),
        };
        assert!(!is_paste_keystroke(&regular_v));

        let ctrl_v = Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
            key: "v".to_string(),
            key_char: None,
        };
        assert!(is_paste_keystroke(&ctrl_v));

        let alt_ctrl_v = Keystroke {
            modifiers: Modifiers {
                control: true,
                alt: true,
                ..Modifiers::default()
            },
            key: "v".to_string(),
            key_char: None,
        };
        assert!(!is_paste_keystroke(&alt_ctrl_v));
    }
}
