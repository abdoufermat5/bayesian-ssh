//! Root `BsshWorkspace` GPUI view, keyboard routing, and Spatial Canvas workstation shell.

mod actions;
mod event_loop;
mod field_keys;
mod helpers;
mod key_handlers;
mod render;
mod workspace_actions;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, atomic::AtomicBool};
use std::time::Instant;

use bayesian_ssh::services::ai::synthesis::ErrorDiagnosisResult;
use bssh_gui_core::app_core::AppCore;
use bssh_gui_core::events::WorkspaceMode;
use bssh_gui_core::pair_client::PairConnectionStatus;
use gpui::{
    App, Context, DevicePixels, FocusHandle, KeyBinding, RenderImage, SvgSize, Task, Window,
    WindowHandle, actions, size,
};
use tokio::sync::Notify;
use uuid::Uuid;

use self::event_loop::spawn_event_loop;
use self::helpers::{
    default_add_host_fields, default_pair_fields, default_snippet_fields, default_tunnel_fields,
    llm_form_from_backend, pqc_policy_from_setting,
};
pub(crate) use self::key_handlers::keystroke_to_terminal_bytes;
use crate::components::motion::MotionState;
use crate::components::resize_handle::{ActiveResize, LayoutSplits};
use crate::components::text_input::TextFieldState;
use crate::components::toast::ToastStack;
use crate::theme_bridge::PqcPolicy;
use crate::views::detached_terminal::DetachedTerminalWindow;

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
    pub editing_host_id: Option<Uuid>,
    pub add_host_active_field: usize,
    pub add_host_fields: [TextFieldState; 6],
    pub spotlight_field: TextFieldState,
    pub spotlight_pq_only: bool,
    pub fleet_search_field: TextFieldState,
    pub fleet_search_focused: bool,
    pub fleet_source_filter: &'static str,
    pub fleet_pq_only: bool,
    pub fleet_sources_open: bool,
    pub source_name_field: TextFieldState,
    pub source_kind_index: usize,
    pub source_config_field: TextFieldState,
    pub source_active_field: Option<usize>,
    pub batch_selected_hosts: Vec<Uuid>,
    pub batch_cmd_field: TextFieldState,
    pub batch_cmd_focused: bool,
    pub selected_local_file: Option<PathBuf>,
    pub selected_remote_file: Option<String>,
    pub sftp_mkdir_field: TextFieldState,
    pub sftp_mkdir_focused: bool,
    pub sftp_selected_host_id: Option<Uuid>,
    pub tunnel_form_open: bool,
    pub tunnel_kind_index: usize,
    pub tunnel_fields: [TextFieldState; 4],
    pub tunnel_active_field: Option<usize>,
    pub tunnel_host_index: usize,
    pub snippet_form_open: bool,
    pub snippet_fields: [TextFieldState; 3],
    pub snippet_risk_index: usize,
    pub snippet_active_field: Option<usize>,
    pub pair_fields: [TextFieldState; 4],
    pub pair_active_field: Option<usize>,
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
    pub replay_speed: f32,
    pub pqc_policy: PqcPolicy,
    pub toasts: ToastStack,
    pub last_diagnosis: Option<ErrorDiagnosisResult>,
    pub term_selection: Option<TermSelection>,
    pub selecting_terminal: Option<(Uuid, (usize, usize))>,
    pub detached_windows: HashMap<Uuid, WindowHandle<DetachedTerminalWindow>>,
    pub(super) aurora_bg: Option<Arc<RenderImage>>,
    pub animation_wake: Arc<AtomicBool>,
    pub(super) animation_notify: Arc<Notify>,
    pub(super) last_sftp_rev: u64,
    pub(super) last_trust_scan_completed: usize,
    pub(super) last_trust_scan_running: bool,
    pub(super) last_pair_status: PairConnectionStatus,
    pub(super) last_tick_at: Instant,
    _event_loop_task: Task<()>,
}

impl BsshWorkspace {
    /// Bootstraps the workspace from `AppCore::bootstrap()` and focuses the root key context.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let t_new = Instant::now();
        let mut core = AppCore::bootstrap();
        let rx = core.bus.subscribe();

        if core.sessions.list_sessions().is_empty() {
            let _ = core.spawn_local_shell("shell");
        }
        core.set_mode(WorkspaceMode::Canvas);
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let animation_wake = Arc::new(AtomicBool::new(true));
        let animation_notify = Arc::new(Notify::new());
        let _event_loop_task = spawn_event_loop(
            rx,
            Arc::clone(&animation_wake),
            Arc::clone(&animation_notify),
            cx,
        );

        let sidebar_open = core.settings.sidebar_open;
        let pqc_policy = pqc_policy_from_setting(core.settings.pqc_policy);
        let onboarding_open = core.should_show_onboarding();
        let t_ssh_cfg = Instant::now();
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

        let last_sftp_rev = core.remote_sftp.revision();
        let last_pair_status = core.pair_client.status();

        Self {
            core,
            focus_handle,
            sidebar_open,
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
            editing_host_id: None,
            add_host_active_field: 0,
            add_host_fields: default_add_host_fields(),
            spotlight_field: TextFieldState::new("Search hosts, tags, or URIs..."),
            spotlight_pq_only: false,
            fleet_search_field: TextFieldState::new("Filter hosts by name, URI, or tag..."),
            fleet_search_focused: false,
            fleet_source_filter: "All",
            fleet_pq_only: false,
            fleet_sources_open: false,
            source_name_field: TextFieldState::new("Source name (e.g. prod-aws)"),
            source_kind_index: 0,
            source_config_field: TextFieldState::new("Config value or JSON (e.g. us-east-1)"),
            source_active_field: None,
            batch_selected_hosts: Vec::new(),
            batch_cmd_field: TextFieldState::new("Command to run across selected hosts..."),
            batch_cmd_focused: false,
            selected_local_file: None,
            selected_remote_file: None,
            sftp_mkdir_field: TextFieldState::new("New remote folder name..."),
            sftp_mkdir_focused: false,
            sftp_selected_host_id: None,
            tunnel_form_open: false,
            tunnel_kind_index: 0,
            tunnel_fields: default_tunnel_fields(),
            tunnel_active_field: None,
            tunnel_host_index: 0,
            snippet_form_open: false,
            snippet_fields: default_snippet_fields(),
            snippet_risk_index: 0,
            snippet_active_field: None,
            pair_fields: default_pair_fields(),
            pair_active_field: None,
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
            replay_progress: 0.0,
            replay_playing: false,
            replay_speed: 1.0,
            pqc_policy,
            toasts: ToastStack::new(),
            last_diagnosis: None,
            term_selection: None,
            selecting_terminal: None,
            detached_windows: HashMap::new(),
            aurora_bg,
            animation_wake,
            animation_notify,
            last_sftp_rev,
            last_trust_scan_completed: 0,
            last_trust_scan_running: false,
            last_pair_status,
            last_tick_at: Instant::now(),
            _event_loop_task,
        }
    }
}
