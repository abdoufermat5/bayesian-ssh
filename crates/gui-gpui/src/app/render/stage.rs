//! Stage switcher and global keyboard action handlers for `BsshWorkspace`.

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use bssh_gui_core::terminal::TerminalSessionSummary;
use gpui::{AnyElement, Context, Div, Stateful, prelude::*};

use crate::app::{
    BsshWorkspace, ClearTerminalScrollback, CloseActiveSession, CloseOverlay,
    CopyTerminalSelection, DetachActiveSession, FindInTerminal, ModeAiJail, ModeCanvas, ModeFiles,
    ModeFleet, ModeFocus, ModeReplay, ModeScheduler, ModeSettings, ModeTrust, NewLocalShell,
    PasteToTerminal, ResetZoomTerminal, SelectAllTerminal, ToggleAiAssistant, ToggleSidebar,
    ToggleSpotlight, ZoomInTerminal, ZoomOutTerminal,
};
use crate::theme_bridge::PaletteTokens;
use crate::views::ai_jail::render_ai_jail;
use crate::views::files::render_files;
use crate::views::fleet::render_fleet;
use crate::views::mission_control::render_mission_control;
use crate::views::replay::render_replay;
use crate::views::scheduler::render_scheduler;
use crate::views::settings::render_settings;
use crate::views::terminal_focus::render_terminal_focus;
use crate::views::trust::render_trust;

impl BsshWorkspace {
    pub(super) fn render_stage(
        &self,
        sessions: &[TerminalSessionSummary],
        tokens: &PaletteTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match self.core.mode {
            WorkspaceMode::Canvas => render_mission_control(self, sessions, tokens, cx),
            WorkspaceMode::Focus => render_terminal_focus(self, sessions, tokens, cx),
            WorkspaceMode::Fleet => render_fleet(self, tokens, cx),
            WorkspaceMode::Files => render_files(self, tokens, cx),
            WorkspaceMode::Trust => render_trust(self, tokens, cx),
            WorkspaceMode::AiJail => render_ai_jail(self, tokens, cx),
            WorkspaceMode::Replay => render_replay(self, tokens, cx),
            WorkspaceMode::Scheduler => render_scheduler(self, tokens, cx),
            WorkspaceMode::Settings => render_settings(self, tokens, cx),
        }
    }

    pub(super) fn clear_transient_focus(&mut self) {
        self.clear_all_field_focus();
    }
}

pub(super) fn attach_action_handlers(
    root: Stateful<Div>,
    cx: &mut Context<BsshWorkspace>,
) -> Stateful<Div> {
    root.on_action(cx.listener(|this, _: &ToggleSpotlight, window, cx| {
        this.add_host_open = false;
        this.editing_host_id = None;
        this.fleet_search_focused = false;
        this.ai_palette_open = false;
        this.ai_assistant.palette_focused = false;
        this.toggle_overlay(OverlayKind::Spotlight);
        window.focus(&this.focus_handle, cx);
        cx.notify();
    }))
    .on_action(cx.listener(|this, _: &ToggleAiAssistant, window, cx| {
        this.toggle_ai_palette(window, cx);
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
        this.clear_transient_focus();
        window.focus(&this.focus_handle, cx);
        cx.notify();
    }))
    .on_action(cx.listener(|this, _: &NewLocalShell, window, cx| {
        match this.core.spawn_local_shell("shell") {
            Ok(_) => {
                this.core.set_overlay(OverlayKind::None);
                this.add_host_open = false;
                this.editing_host_id = None;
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
            crate::components::terminal_element::evict_terminal_row_cache(sid);
            this.core.close_session_and_refocus(sid);
            if this
                .term_selection
                .is_some_and(|(sel_sid, _, _)| sel_sid == sid)
            {
                this.term_selection = None;
            }
            if this
                .selecting_terminal
                .is_some_and(|(sel_sid, _)| sel_sid == sid)
            {
                this.selecting_terminal = None;
            }
            this.term_search.remove(&sid);
            this.term_zoom.remove(&sid);
            this.visual_bell_until.remove(&sid);
            if this
                .hovered_link
                .as_ref()
                .is_some_and(|(link_sid, _)| *link_sid == sid)
            {
                this.hovered_link = None;
            }
            if this
                .term_context_menu
                .as_ref()
                .is_some_and(|menu| menu.session_id == sid)
            {
                this.term_context_menu = None;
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
        if let Some((sid, _, _)) = this.term_selection
            && this.copy_terminal_selection(sid, cx)
        {
            cx.notify();
        }
    }))
    .on_action(cx.listener(|this, _: &PasteToTerminal, _window, cx| {
        if let Some(item) = cx.read_from_clipboard()
            && let Some(text) = item.text()
            && !text.is_empty()
        {
            this.handle_paste_action(text, cx);
        }
    }))
    .on_action(cx.listener(|this, _: &FindInTerminal, window, cx| {
        if matches!(this.core.mode, WorkspaceMode::Focus | WorkspaceMode::Canvas)
            && let Some(sid) = this.core.active_session_id()
        {
            let is_open = this.term_search.get(&sid).is_some_and(|s| s.open);
            if is_open {
                this.close_terminal_search(sid);
            } else {
                this.open_terminal_search(sid);
            }
            window.focus(&this.focus_handle, cx);
            cx.notify();
        }
    }))
    .on_action(cx.listener(|this, _: &SelectAllTerminal, _window, cx| {
        if this.core.overlay == OverlayKind::None
            && matches!(this.core.mode, WorkspaceMode::Focus | WorkspaceMode::Canvas)
            && let Some(sid) = this.core.active_session_id()
        {
            this.select_all_terminal(sid);
            cx.notify();
        }
    }))
    .on_action(
        cx.listener(|this, _: &ClearTerminalScrollback, _window, cx| {
            if this.core.overlay == OverlayKind::None
                && matches!(this.core.mode, WorkspaceMode::Focus | WorkspaceMode::Canvas)
                && let Some(sid) = this.core.active_session_id()
            {
                this.clear_terminal_scrollback(sid);
                cx.notify();
            }
        }),
    )
    .on_action(cx.listener(|this, _: &ZoomInTerminal, _window, cx| {
        if matches!(this.core.mode, WorkspaceMode::Focus | WorkspaceMode::Canvas)
            && let Some(sid) = this.core.active_session_id()
        {
            this.adjust_session_zoom(sid, 1.0);
            cx.notify();
        }
    }))
    .on_action(cx.listener(|this, _: &ZoomOutTerminal, _window, cx| {
        if matches!(this.core.mode, WorkspaceMode::Focus | WorkspaceMode::Canvas)
            && let Some(sid) = this.core.active_session_id()
        {
            this.adjust_session_zoom(sid, -1.0);
            cx.notify();
        }
    }))
    .on_action(cx.listener(|this, _: &ResetZoomTerminal, _window, cx| {
        if matches!(this.core.mode, WorkspaceMode::Focus | WorkspaceMode::Canvas)
            && let Some(sid) = this.core.active_session_id()
        {
            this.reset_session_zoom(sid);
            cx.notify();
        }
    }))
    .on_action(cx.listener(|this, _: &CloseOverlay, _window, cx| {
        this.handle_close_overlay_action(cx);
    }))
    .on_key_down(cx.listener(BsshWorkspace::handle_key_down))
    .on_action(cx.listener(|this, _: &ModeFocus, window, cx| {
        this.core.set_mode(WorkspaceMode::Focus);
        this.core.set_overlay(OverlayKind::None);
        this.clear_transient_focus();
        window.focus(&this.focus_handle, cx);
        cx.notify();
    }))
    .on_action(cx.listener(|this, _: &ModeCanvas, window, cx| {
        this.core.set_mode(WorkspaceMode::Canvas);
        this.core.set_overlay(OverlayKind::None);
        this.clear_transient_focus();
        window.focus(&this.focus_handle, cx);
        cx.notify();
    }))
    .on_action(cx.listener(|this, _: &ModeFleet, window, cx| {
        this.core.set_mode(WorkspaceMode::Fleet);
        this.core.set_overlay(OverlayKind::None);
        this.clear_transient_focus();
        window.focus(&this.focus_handle, cx);
        cx.notify();
    }))
    .on_action(cx.listener(|this, _: &ModeFiles, window, cx| {
        if !this
            .core
            .settings
            .modules
            .is_mode_enabled(WorkspaceMode::Files)
        {
            return;
        }
        this.core.set_mode(WorkspaceMode::Files);
        this.core.set_overlay(OverlayKind::None);
        this.clear_transient_focus();
        window.focus(&this.focus_handle, cx);
        cx.notify();
    }))
    .on_action(cx.listener(|this, _: &ModeTrust, window, cx| {
        if !this
            .core
            .settings
            .modules
            .is_mode_enabled(WorkspaceMode::Trust)
        {
            return;
        }
        this.core.refresh_local_ssh_keys();
        this.core.set_mode(WorkspaceMode::Trust);
        this.core.set_overlay(OverlayKind::None);
        this.clear_transient_focus();
        window.focus(&this.focus_handle, cx);
        cx.notify();
    }))
    .on_action(cx.listener(|this, _: &ModeAiJail, window, cx| {
        if !this
            .core
            .settings
            .modules
            .is_mode_enabled(WorkspaceMode::AiJail)
        {
            return;
        }
        let ws_name = this.core.active_workspace.clone();
        this.core.ai_control.refresh_for_workspace(&ws_name);
        this.core.set_mode(WorkspaceMode::AiJail);
        this.core.set_overlay(OverlayKind::None);
        this.clear_transient_focus();
        window.focus(&this.focus_handle, cx);
        cx.notify();
    }))
    .on_action(cx.listener(|this, _: &ModeReplay, window, cx| {
        if !this
            .core
            .settings
            .modules
            .is_mode_enabled(WorkspaceMode::Replay)
        {
            return;
        }
        this.core.set_mode(WorkspaceMode::Replay);
        this.core.set_overlay(OverlayKind::None);
        this.clear_transient_focus();
        window.focus(&this.focus_handle, cx);
        cx.notify();
    }))
    .on_action(cx.listener(|this, _: &ModeScheduler, window, cx| {
        if !this
            .core
            .settings
            .modules
            .is_mode_enabled(WorkspaceMode::Scheduler)
        {
            return;
        }
        this.core.refresh_scheduler();
        this.core.set_mode(WorkspaceMode::Scheduler);
        this.core.set_overlay(OverlayKind::None);
        this.clear_transient_focus();
        window.focus(&this.focus_handle, cx);
        cx.notify();
    }))
    .on_action(cx.listener(|this, _: &ModeSettings, window, cx| {
        this.sync_llm_form_from_core();
        this.terminal_font_field
            .set_value(this.core.settings.terminal.font_family.clone());
        this.core.set_mode(WorkspaceMode::Settings);
        this.core.set_overlay(OverlayKind::None);
        this.clear_transient_focus();
        window.focus(&this.focus_handle, cx);
        cx.notify();
    }))
}
