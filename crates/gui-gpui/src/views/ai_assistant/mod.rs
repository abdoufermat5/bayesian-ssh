//! Inline AI Quick Palette (`Ctrl+Shift+I` / `Cmd+Shift+I`), collapsible right-side Agent Panel,
//! and express BYOK onboarding wired to `bssh_gui_core::ai_control`.

mod bridge;
mod keys;
mod markdown;
mod onboarding;
mod palette;
mod panel;

use std::collections::HashSet;
use std::sync::Arc;

use bssh_gui_core::ai_control::{AgentTarget, AgentTurnRequest, QuickAiAction};
use bssh_gui_core::events::{OverlayKind, ToastLevel, WorkspaceMode};
use gpui::{ClipboardItem, Context, ScrollHandle, Window};
use uuid::Uuid;

use self::bridge::{SessionManagerBridge, quick_action_default_prompt};
pub use self::palette::render_ai_palette;
pub use self::panel::render_agent_panel;
use crate::app::BsshWorkspace;
use crate::components::text_input::TextFieldState;

/// UI-only transient state for the AI Assistant palette, panel, approval card, and onboarding.
pub struct AiAssistantUiState {
    pub palette_field: TextFieldState,
    pub palette_focused: bool,
    pub palette_action: QuickAiAction,
    pub attached_selection: Option<(Uuid, String)>,
    pub composer_field: TextFieldState,
    pub composer_focused: bool,
    pub approval_edit_open: bool,
    pub approval_edit_id: Option<Uuid>,
    pub approval_edit_field: TextFieldState,
    pub approval_edit_focused: bool,
    pub approval_reframe_open: bool,
    pub approval_reframe_field: TextFieldState,
    pub approval_reframe_focused: bool,
    pub expanded_reasoning: HashSet<Uuid>,
    pub expanded_steps: HashSet<Uuid>,
    pub onboarding_active_field: Option<usize>,
    pub model_picker_open: bool,
    pub editing_profile_id: Option<String>,
    pub editing_profile_label: Option<String>,
    pub thread_scroll: ScrollHandle,
}

impl Default for AiAssistantUiState {
    fn default() -> Self {
        Self {
            palette_field: TextFieldState::new(
                "Ask, explain, generate a command, or fix the last error…",
            ),
            palette_focused: false,
            palette_action: QuickAiAction::Ask,
            attached_selection: None,
            composer_field: TextFieldState::new("Follow-up instruction for the assistant…"),
            composer_focused: false,
            approval_edit_open: false,
            approval_edit_id: None,
            approval_edit_field: TextFieldState::new("Edit command before running…"),
            approval_edit_focused: false,
            approval_reframe_open: false,
            approval_reframe_field: TextFieldState::new("Steer the agent (e.g. read-only only)…"),
            approval_reframe_focused: false,
            expanded_reasoning: HashSet::new(),
            expanded_steps: HashSet::new(),
            onboarding_active_field: None,
            model_picker_open: false,
            editing_profile_id: None,
            editing_profile_label: None,
            thread_scroll: ScrollHandle::new(),
        }
    }
}

impl BsshWorkspace {
    /// Toggles the floating `Ctrl+Shift+I` / `Cmd+Shift+I` inline AI Assistant palette.
    pub fn toggle_ai_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ai_palette_open {
            self.ai_palette_open = false;
            self.ai_assistant.palette_focused = false;
            return;
        }
        self.core.set_overlay(OverlayKind::None);
        self.clear_all_field_focus();
        self.ai_palette_open = true;
        self.ai_assistant.palette_focused = true;
        self.ai_assistant.palette_action = QuickAiAction::Ask;
        if let Some(sid) = self.core.active_session_id()
            && let Some((sel_sid, start, end)) = self.term_selection
            && sel_sid == sid
            && start != end
        {
            let text = self.core.sessions.extract_text_grid(sid, start, end);
            if !text.trim().is_empty() {
                self.ai_assistant.attached_selection = Some((sid, text));
                self.ai_assistant.palette_action = QuickAiAction::ExplainSelection;
            }
        }
        window.focus(&self.focus_handle, cx);
    }

    /// Opens the AI Assistant in `ExplainSelection` (or another quick action) mode
    /// with the selected terminal text attached as context — never leaves Focus/Canvas.
    pub fn open_ai_assistant_for_selection(
        &mut self,
        session_id: Uuid,
        selected: String,
        action: QuickAiAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.core.set_overlay(OverlayKind::None);
        self.clear_all_field_focus();
        if !matches!(self.core.mode, WorkspaceMode::Focus | WorkspaceMode::Canvas) {
            self.core.set_mode(WorkspaceMode::Focus);
        }
        self.core.set_active_session(session_id);
        self.ai_assistant.attached_selection = Some((session_id, selected));
        self.ai_assistant.palette_action = action;
        self.ai_palette_open = true;
        self.ai_assistant.palette_focused = true;
        self.ai_panel_open = true;
        self.push_toast("Selection attached to AI Assistant");
        window.focus(&self.focus_handle, cx);
    }

    /// Escalates a diagnosis or error prompt directly into the collapsible right-side Agent Panel.
    pub fn open_ai_assistant_with_prompt(
        &mut self,
        prompt: String,
        action: QuickAiAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.core.set_overlay(OverlayKind::None);
        self.clear_all_field_focus();
        if !matches!(self.core.mode, WorkspaceMode::Focus | WorkspaceMode::Canvas) {
            self.core.set_mode(WorkspaceMode::Focus);
        }
        self.ai_palette_open = false;
        self.ai_assistant.palette_focused = false;
        self.ai_panel_open = true;
        self.ai_assistant.composer_field.set_value(prompt.clone());
        self.ai_assistant.composer_focused = true;
        self.submit_ai_turn(prompt, action, window, cx);
    }

    /// Starts a new assistant turn for the active session and auto-opens the Agent Panel.
    pub fn submit_ai_turn(
        &mut self,
        raw_prompt: String,
        action: QuickAiAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sid) = self.core.active_session_id() else {
            self.push_toast_with_level(ToastLevel::Warning, "No active terminal session");
            return;
        };
        let prompt = {
            let trimmed = raw_prompt.trim();
            if trimmed.is_empty() {
                quick_action_default_prompt(action).to_string()
            } else {
                trimmed.to_string()
            }
        };
        let selection = self
            .ai_assistant
            .attached_selection
            .take()
            .filter(|(sel_sid, _)| *sel_sid == sid)
            .map(|(_, text)| text);
        let tail = self.core.sessions.tail_lines(sid, 80);
        let session = self.active_session();
        let cwd = session
            .as_ref()
            .and_then(|s| s.cwd.clone().filter(|c| !c.trim().is_empty()));
        let host_label = session
            .as_ref()
            .map(|s| s.title.clone())
            .unwrap_or_else(|| "session".to_string());
        let last_error_block = session.as_ref().and_then(|s| s.last_error_block.clone());
        let shell_state = self.core.sessions.shell_state(sid);
        let vault_secrets = session
            .as_ref()
            .and_then(|s| {
                bayesian_ssh::config::AppConfig::load(Some(self.core.active_workspace.clone()))
                    .ok()
                    .map(|cfg| bssh_gui_core::cached_secrets_for_host(&cfg, &s.host_uri))
            })
            .unwrap_or_default();

        let bridge = Arc::new(SessionManagerBridge {
            sessions: self.core.sessions.clone(),
        });
        let req = AgentTurnRequest {
            session_id: sid,
            prompt,
            action,
            host_label,
            cwd,
            selection,
            last_error_block,
            visible_tail: tail,
            shell_state,
            vault_secrets,
        };
        self.core.ai_control.start_agent_turn(req, bridge);

        self.ai_palette_open = false;
        self.ai_assistant.palette_focused = false;
        self.ai_assistant.palette_field.clear();
        self.ai_assistant.composer_field.clear();
        self.ai_panel_open = true;
        // Return keyboard focus immediately to the shell so the user can keep interacting freely.
        self.ai_assistant.composer_focused = false;
        self.ai_assistant.onboarding_active_field = None;
        self.ai_assistant.model_picker_open = false;
        self.ai_assistant.approval_edit_open = false;
        self.ai_assistant.approval_edit_focused = false;
        self.ai_assistant.approval_reframe_open = false;
        self.ai_assistant.approval_reframe_focused = false;
        self.ai_assistant.model_picker_open = false;
        self.ai_assistant.thread_scroll.scroll_to_bottom();
        self.wake_animations();
        window.focus(&self.focus_handle, cx);
    }

    /// Spawns (or switches to) a dedicated PTY tab badged `Agent` on the same host as `parent_sid`.
    pub fn open_or_create_dedicated_agent_session(&mut self, parent_sid: Uuid) {
        let state = self.core.ai_control.agent_session_state(parent_sid);
        if let AgentTarget::DedicatedAgentSession(Some(existing_id)) = state.target {
            let alive = self
                .core
                .sessions
                .list_sessions()
                .iter()
                .any(|s| s.id == existing_id);
            if alive {
                return;
            }
        }
        let parent_summary = self
            .core
            .sessions
            .list_sessions()
            .into_iter()
            .find(|s| s.id == parent_sid);
        let target_host = parent_summary.as_ref().and_then(|s| {
            self.core
                .fleet
                .iter()
                .find(|h| h.host_uri == s.host_uri)
                .map(|h| h.id)
        });
        let spawned = if let Some(host_id) = target_host {
            self.core.connect_fleet_item(host_id)
        } else {
            self.core.spawn_local_shell_in_place("Agent")
        };
        match spawned {
            Ok(agent_sid) => {
                // Keep focus on the user's primary session so the dedicated agent runs beside it.
                self.core.set_active_session(parent_sid);
                if self.core.mode == WorkspaceMode::Focus && self.focus_pane_count < 2 {
                    self.focus_pane_count = 2;
                }
                self.core.ai_control.set_agent_target(
                    parent_sid,
                    AgentTarget::DedicatedAgentSession(Some(agent_sid)),
                );
                self.push_toast("Opened dedicated Agent session on host");
            }
            Err(err) => {
                self.push_toast_with_level(
                    ToastLevel::Error,
                    format!("Failed to open dedicated Agent session: {err}"),
                );
            }
        }
    }

    /// Exports the active session's agent thread as Markdown to the clipboard.
    pub fn export_ai_thread_markdown(&mut self, session_id: Uuid, cx: &mut Context<Self>) {
        let md = self.core.ai_control.export_thread_markdown(session_id);
        if md.trim().is_empty() {
            self.push_toast_with_level(ToastLevel::Warning, "Assistant thread is empty");
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(md));
        self.push_toast_with_level(ToastLevel::Success, "Copied assistant thread as Markdown");
    }
}
