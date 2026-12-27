//! Root `BsshWorkspace` GPUI view, keyboard actions, and Spatial Canvas shell.

use bssh_gui_core::app_core::AppCore;
use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use bssh_gui_core::terminal::TerminalSessionSummary;
use gpui::{
    AnyElement, App, Context, FocusHandle, FontWeight, KeyBinding, Window, actions, div,
    prelude::*, px,
};
use uuid::Uuid;

use crate::components::dock::render_dock;
use crate::components::overlays::render_active_overlay;
use crate::components::top_bar::render_top_bar;
use crate::theme_bridge::{FONT_MONO, FONT_UI, PaletteTokens, PqcPolicy, hex_alpha, shadow_island};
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
        ModeCanvas,
        ModeFocus,
        ModeFleet,
        ModeFiles,
        ModeTrust,
        ModeAiJail,
        ModeReplay,
        ModeSettings,
        CloseOverlay,
    ]
);

/// Registers global keyboard shortcuts for the Spatial Canvas workstation.
pub fn bind_workspace_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-k", ToggleSpotlight, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-k", ToggleSpotlight, Some("BsshWorkspace")),
        KeyBinding::new("escape", CloseOverlay, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-1", ModeCanvas, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-2", ModeFleet, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-3", ModeFiles, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-4", ModeAiJail, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-5", ModeTrust, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-6", ModeReplay, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-7", ModeSettings, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-shift-f", ModeFocus, Some("BsshWorkspace")),
    ]);
}

/// Top-level GPU-accelerated Spatial Canvas workstation state.
pub struct BsshWorkspace {
    pub core: AppCore,
    pub focus_handle: FocusHandle,
    pub active_environment: String,
    pub spotlight_query: String,
    pub spotlight_pq_only: bool,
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
}

impl BsshWorkspace {
    /// Bootstraps the workspace from `AppCore::bootstrap()` and focuses the root key context.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let core = AppCore::bootstrap();
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        Self {
            core,
            focus_handle,
            active_environment: "hybrid-mesh".to_string(),
            spotlight_query: String::new(),
            spotlight_pq_only: false,
            fleet_source_filter: "All",
            fleet_pq_only: false,
            batch_selected_hosts: Vec::new(),
            focus_pane_count: 2,
            broadcast_prod_locked: true,
            wire_route_mode: false,
            selected_topology_node: None,
            selected_ai_index: 0,
            selected_replay_index: 0,
            replay_progress: 0.58,
            replay_playing: false,
            pqc_policy: PqcPolicy::Prefer,
            last_toast: None,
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
                .top(px(62.0))
                .right(px(18.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(10.0))
                .bg(tokens.bg_elevated)
                .border_1()
                .border_color(tokens.tint(tokens.accent_sage, 0.42))
                .shadow(shadow_island())
                .cursor_pointer()
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.last_toast = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.accent_sage)
                        .child("STATUS"),
                )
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
        let bg_base = if self.core.effects.window_blur {
            tokens.tint(tokens.bg_base, 0.84)
        } else {
            tokens.bg_base
        };
        let aurora_alpha = if self.core.effects.reduced_motion {
            (self.core.effects.aurora_opacity * 0.5).clamp(0.0, 0.25)
        } else {
            self.core.effects.aurora_opacity.clamp(0.0, 0.45)
        };

        let mut root = div()
            .id("bssh-workspace-root")
            .track_focus(&self.focus_handle)
            .key_context("BsshWorkspace")
            .on_action(cx.listener(|this, _: &ToggleSpotlight, _window, cx| {
                this.toggle_overlay(OverlayKind::Spotlight);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &CloseOverlay, _window, cx| {
                this.core.set_overlay(OverlayKind::None);
                this.last_toast = None;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeCanvas, _window, cx| {
                this.core.set_mode(WorkspaceMode::Canvas);
                this.core.set_overlay(OverlayKind::None);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeFocus, _window, cx| {
                this.core.set_mode(WorkspaceMode::Focus);
                this.core.set_overlay(OverlayKind::None);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeFleet, _window, cx| {
                this.core.set_mode(WorkspaceMode::Fleet);
                this.core.set_overlay(OverlayKind::None);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeFiles, _window, cx| {
                this.core.set_mode(WorkspaceMode::Files);
                this.core.set_overlay(OverlayKind::None);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeTrust, _window, cx| {
                this.core.set_mode(WorkspaceMode::Trust);
                this.core.set_overlay(OverlayKind::None);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeAiJail, _window, cx| {
                this.core.set_mode(WorkspaceMode::AiJail);
                this.core.set_overlay(OverlayKind::None);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeReplay, _window, cx| {
                this.core.set_mode(WorkspaceMode::Replay);
                this.core.set_overlay(OverlayKind::None);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeSettings, _window, cx| {
                this.core.set_mode(WorkspaceMode::Settings);
                this.core.set_overlay(OverlayKind::None);
                cx.notify();
            }))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .bg(bg_base)
            .font_family(FONT_UI)
            .text_color(tokens.text_primary)
            // Quiet ambient corner wash (sage-teal + steel only — zero violet/pink)
            .child(
                div()
                    .absolute()
                    .top(px(-140.0))
                    .left(px(-120.0))
                    .w(px(520.0))
                    .h(px(340.0))
                    .rounded_full()
                    .bg(hex_alpha(0x67A89E, aurora_alpha * 0.22)),
            )
            .child(
                div()
                    .absolute()
                    .bottom(px(-160.0))
                    .right(px(-100.0))
                    .w(px(500.0))
                    .h(px(320.0))
                    .rounded_full()
                    .bg(hex_alpha(0x7C9BB8, aurora_alpha * 0.18)),
            )
            // Foreground Spatial Canvas chrome
            .child(render_top_bar(self, &tokens, cx))
            .child(self.render_stage(&tokens, cx))
            .child(render_dock(self, &tokens, cx));

        if let Some(overlay) = render_active_overlay(self, &tokens, cx) {
            root = root.child(overlay);
        }

        if let Some(toast) = self.render_toast(&tokens, cx) {
            root = root.child(toast);
        }

        root
    }
}
