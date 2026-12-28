//! Root `BsshWorkspace` GPUI view, keyboard routing, and Spatial Canvas workstation shell.

mod actions;
mod event_loop;
mod field_keys;
mod field_keys_extra;
mod helpers;
mod key_handlers;
mod parity_actions;
mod render;
mod terminal_actions;
mod workspace_actions;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, atomic::AtomicBool};
use std::time::Instant;

use bayesian_ssh::services::ai::synthesis::ErrorDiagnosisResult;
use bssh_gui_core::app_core::AppCore;
use bssh_gui_core::events::WorkspaceMode;
use bssh_gui_core::pair_client::PairConnectionStatus;
use bssh_gui_core::terminal::GridPoint;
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
pub(crate) use self::terminal_actions::open_terminal_url;
use crate::components::motion::MotionState;
use crate::components::overlays::PendingConfirmAction;
use crate::components::resize_handle::{ActiveResize, LayoutSplits};
use crate::components::terminal_context_menu::TerminalContextMenuState;
use crate::components::terminal_search_bar::TerminalSearchState;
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
        FindInTerminal,
        SelectAllTerminal,
        ClearTerminalScrollback,
        ZoomInTerminal,
        ZoomOutTerminal,
        ResetZoomTerminal,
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
        KeyBinding::new("ctrl-shift-p", ToggleSpotlight, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-shift-b", ToggleSidebar, Some("BsshWorkspace")),
        KeyBinding::new("cmd-b", ToggleSidebar, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-shift-t", NewLocalShell, Some("BsshWorkspace")),
        KeyBinding::new("cmd-t", NewLocalShell, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-shift-w", CloseActiveSession, Some("BsshWorkspace")),
        KeyBinding::new("cmd-w", CloseActiveSession, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-shift-d", DetachActiveSession, Some("BsshWorkspace")),
        KeyBinding::new("cmd-shift-d", DetachActiveSession, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-shift-c", CopyTerminalSelection, Some("BsshWorkspace")),
        KeyBinding::new("cmd-c", CopyTerminalSelection, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-shift-v", PasteToTerminal, Some("BsshWorkspace")),
        KeyBinding::new("cmd-v", PasteToTerminal, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-shift-f", FindInTerminal, Some("BsshWorkspace")),
        KeyBinding::new("cmd-f", FindInTerminal, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-shift-a", SelectAllTerminal, Some("BsshWorkspace")),
        KeyBinding::new("cmd-a", SelectAllTerminal, Some("BsshWorkspace")),
        KeyBinding::new(
            "ctrl-shift-k",
            ClearTerminalScrollback,
            Some("BsshWorkspace"),
        ),
        KeyBinding::new(
            "cmd-shift-k",
            ClearTerminalScrollback,
            Some("BsshWorkspace"),
        ),
        KeyBinding::new("ctrl-=", ZoomInTerminal, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-+", ZoomInTerminal, Some("BsshWorkspace")),
        KeyBinding::new("cmd-=", ZoomInTerminal, Some("BsshWorkspace")),
        KeyBinding::new("cmd-+", ZoomInTerminal, Some("BsshWorkspace")),
        KeyBinding::new("ctrl--", ZoomOutTerminal, Some("BsshWorkspace")),
        KeyBinding::new("cmd--", ZoomOutTerminal, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-0", ResetZoomTerminal, Some("BsshWorkspace")),
        KeyBinding::new("cmd-0", ResetZoomTerminal, Some("BsshWorkspace")),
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

/// `(session_id, start, end)` grid-absolute coordinates for active terminal text selection.
pub type TermSelection = (Uuid, GridPoint, GridPoint);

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
    pub add_host_fields: [TextFieldState; 8],
    pub add_host_route_mode: usize,
    pub add_host_forward_agent: bool,
    pub add_host_use_kerberos: bool,
    pub add_host_jump_via_hypervisor: bool,
    pub add_host_local_overrides: Vec<String>,
    pub add_host_is_synced: bool,
    pub add_host_hypervisor_node: Option<String>,
    pub pending_confirm: Option<PendingConfirmAction>,
    pub settings_tab: usize,
    pub vault_passphrase_field: TextFieldState,
    pub vault_passphrase_focused: bool,
    pub vault_secret_field: TextFieldState,
    pub vault_secret_focused: bool,
    pub vault_host_index: usize,
    pub vault_is_bastion: bool,
    pub spotlight_field: TextFieldState,
    pub spotlight_pq_only: bool,
    pub fleet_search_field: TextFieldState,
    pub fleet_search_focused: bool,
    pub fleet_source_filter: &'static str,
    pub fleet_tag_filter: Option<String>,
    pub fleet_pq_only: bool,
    pub fleet_grouped_view: bool,
    pub fleet_collapsed_groups: HashSet<String>,
    pub fleet_banner_dismissed: bool,
    pub fleet_sources_open: bool,
    pub source_name_field: TextFieldState,
    pub source_kind_index: usize,
    pub source_editing_id: Option<Uuid>,
    pub source_form_fields: HashMap<String, TextFieldState>,
    pub source_form_bools: HashMap<String, bool>,
    pub source_form_selects: HashMap<String, String>,
    pub source_active_key: Option<String>,
    pub source_show_advanced: bool,
    pub source_discover_open: bool,
    pub source_pending_remove: Option<(Uuid, String)>,
    pub source_testing: bool,
    pub batch_selected_hosts: Vec<Uuid>,
    pub bulk_bastion_open: bool,
    pub bulk_bastion_field: TextFieldState,
    pub bulk_bastion_user_field: TextFieldState,
    pub bulk_bastion_active: Option<usize>,
    pub batch_cmd_field: TextFieldState,
    pub batch_cmd_focused: bool,
    pub selected_local_file: Option<PathBuf>,
    pub selected_remote_file: Option<String>,
    pub sftp_mkdir_field: TextFieldState,
    pub sftp_mkdir_focused: bool,
    pub sftp_path_field: TextFieldState,
    pub sftp_path_focused: bool,
    pub sftp_filter_field: TextFieldState,
    pub sftp_filter_focused: bool,
    pub sftp_rename_target: Option<String>,
    pub sftp_rename_field: TextFieldState,
    pub sftp_rename_focused: bool,
    pub sftp_selected_host_id: Option<Uuid>,
    pub tunnel_form_open: bool,
    pub tunnel_kind_index: usize,
    pub tunnel_fields: [TextFieldState; 4],
    pub tunnel_active_field: Option<usize>,
    pub tunnel_host_index: usize,
    pub snippet_form_open: bool,
    pub editing_snippet_id: Option<Uuid>,
    pub snippet_fields: [TextFieldState; 3],
    pub snippet_risk_index: usize,
    pub snippet_active_field: Option<usize>,
    pub snippet_var_field: TextFieldState,
    pub snippet_var_focused: bool,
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
    pub trust_tab: usize,
    pub trust_copy_host_index: usize,
    pub keygen_open: bool,
    pub keygen_name_field: TextFieldState,
    pub keygen_focused: bool,
    pub keygen_type_index: usize,
    pub krb_principal_field: TextFieldState,
    pub krb_password_field: TextFieldState,
    pub krb_active_field: Option<usize>,
    pub teams_passphrase_field: TextFieldState,
    pub teams_passphrase_focused: bool,
    pub replay_tab: usize,
    pub history_filter: usize,
    pub history_search_field: TextFieldState,
    pub history_search_focused: bool,
    pub selected_replay_index: usize,
    pub replay_progress: f32,
    pub replay_playing: bool,
    pub replay_speed: f32,
    pub pqc_policy: PqcPolicy,
    pub toasts: ToastStack,
    pub last_diagnosis: Option<ErrorDiagnosisResult>,
    pub term_selection: Option<TermSelection>,
    pub selecting_terminal: Option<(Uuid, GridPoint)>,
    pub term_search: HashMap<Uuid, TerminalSearchState>,
    pub term_zoom: HashMap<Uuid, f32>,
    pub term_context_menu: Option<TerminalContextMenuState>,
    pub hovered_link: Option<(Uuid, String)>,
    pub visual_bell_until: HashMap<Uuid, Instant>,
    pub terminal_font_field: TextFieldState,
    pub terminal_font_focused: bool,
    pub detached_windows: HashMap<Uuid, WindowHandle<DetachedTerminalWindow>>,
    pub(super) aurora_bg: Option<Arc<RenderImage>>,
    pub animation_wake: Arc<AtomicBool>,
    pub(super) animation_notify: Arc<Notify>,
    pub(super) last_sftp_rev: u64,
    pub(super) last_trust_rev: u64,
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
        let last_trust_rev = core.trust.revision();
        let last_pair_status = core.pair_client.status();
        let dock_hovered = core.settings.dock_always_expanded;
        let terminal_font_family = core.settings.terminal.font_family.clone();

        Self {
            core,
            focus_handle,
            sidebar_open,
            dock_hovered,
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
            add_host_route_mode: 0,
            add_host_forward_agent: false,
            add_host_use_kerberos: false,
            add_host_jump_via_hypervisor: false,
            add_host_local_overrides: Vec::new(),
            add_host_is_synced: false,
            add_host_hypervisor_node: None,
            pending_confirm: None,
            settings_tab: 0,
            vault_passphrase_field: TextFieldState::new("Enter vault passphrase..."),
            vault_passphrase_focused: false,
            vault_secret_field: TextFieldState::new("Enter password to store..."),
            vault_secret_focused: false,
            vault_host_index: 0,
            vault_is_bastion: false,
            spotlight_field: TextFieldState::new("Search hosts, tags, or URIs..."),
            spotlight_pq_only: false,
            fleet_search_field: TextFieldState::new("Filter hosts by name, URI, or tag..."),
            fleet_search_focused: false,
            fleet_source_filter: "All",
            fleet_tag_filter: None,
            fleet_pq_only: false,
            fleet_grouped_view: false,
            fleet_collapsed_groups: HashSet::new(),
            fleet_banner_dismissed: false,
            fleet_sources_open: false,
            source_name_field: TextFieldState::new("Source name (e.g. prod-pve)"),
            source_kind_index: 0,
            source_editing_id: None,
            source_form_fields: HashMap::new(),
            source_form_bools: HashMap::new(),
            source_form_selects: HashMap::new(),
            source_active_key: None,
            source_show_advanced: false,
            source_discover_open: false,
            source_pending_remove: None,
            source_testing: false,
            batch_selected_hosts: Vec::new(),
            bulk_bastion_open: false,
            bulk_bastion_field: TextFieldState::new("Bastion host (empty to clear)..."),
            bulk_bastion_user_field: TextFieldState::new("Bastion user (optional)..."),
            bulk_bastion_active: None,
            batch_cmd_field: TextFieldState::new("Command to run across selected hosts..."),
            batch_cmd_focused: false,
            selected_local_file: None,
            selected_remote_file: None,
            sftp_mkdir_field: TextFieldState::new("New remote folder name..."),
            sftp_mkdir_focused: false,
            sftp_path_field: TextFieldState::new("Remote path (e.g. ~ or /var/log)"),
            sftp_path_focused: false,
            sftp_filter_field: TextFieldState::new("Filter remote files..."),
            sftp_filter_focused: false,
            sftp_rename_target: None,
            sftp_rename_field: TextFieldState::new("New filename..."),
            sftp_rename_focused: false,
            sftp_selected_host_id: None,
            tunnel_form_open: false,
            tunnel_kind_index: 0,
            tunnel_fields: default_tunnel_fields(),
            tunnel_active_field: None,
            tunnel_host_index: 0,
            snippet_form_open: false,
            editing_snippet_id: None,
            snippet_fields: default_snippet_fields(),
            snippet_risk_index: 0,
            snippet_active_field: None,
            snippet_var_field: TextFieldState::new("env=prod, service=nginx"),
            snippet_var_focused: false,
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
            trust_tab: 0,
            trust_copy_host_index: 0,
            keygen_open: false,
            keygen_name_field: TextFieldState::new("Key name (e.g. id_prod_ed25519)"),
            keygen_focused: false,
            keygen_type_index: 0,
            krb_principal_field: TextFieldState::new("Principal (e.g. alice@EXAMPLE.COM)"),
            krb_password_field: TextFieldState::new("Kerberos password..."),
            krb_active_field: None,
            teams_passphrase_field: TextFieldState::new("Teams vault passphrase..."),
            teams_passphrase_focused: false,
            replay_tab: 0,
            history_filter: 0,
            history_search_field: TextFieldState::new("Filter host or timestamp..."),
            history_search_focused: false,
            selected_replay_index: 0,
            replay_progress: 0.0,
            replay_playing: false,
            replay_speed: 1.0,
            pqc_policy,
            toasts: ToastStack::new(),
            last_diagnosis: None,
            term_selection: None,
            selecting_terminal: None,
            term_search: HashMap::new(),
            term_zoom: HashMap::new(),
            term_context_menu: None,
            hovered_link: None,
            visual_bell_until: HashMap::new(),
            terminal_font_field: TextFieldState::with_value("JetBrains Mono", terminal_font_family),
            terminal_font_focused: false,
            detached_windows: HashMap::new(),
            aurora_bg,
            animation_wake,
            animation_notify,
            last_sftp_rev,
            last_trust_rev,
            last_trust_scan_completed: 0,
            last_trust_scan_running: false,
            last_pair_status,
            last_tick_at: Instant::now(),
            _event_loop_task,
        }
    }
}
