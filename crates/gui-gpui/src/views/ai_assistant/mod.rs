//! Inline AI Quick Palette (`Ctrl+Shift+I` / `Cmd+Shift+I`), collapsible right-side Agent Panel,
//! and express BYOK onboarding wired to `bssh_gui_core::ai_control`.

mod markdown;
mod onboarding;
mod panel;

use std::collections::HashSet;
use std::sync::Arc;

use bssh_gui_core::ai_control::{
    AgentContextSummary, AgentHostBridge, AgentTarget, AgentTurnRequest, QuickAiAction,
};
use bssh_gui_core::events::{OverlayKind, ToastLevel, WorkspaceMode};
use bssh_gui_core::osc::{CommandBlock, ShellRunState};
use bssh_gui_core::terminal::{SessionManager, TerminalSessionSummary};

struct SessionManagerBridge {
    sessions: SessionManager,
}

impl AgentHostBridge for SessionManagerBridge {
    fn send_command(&self, session_id: Uuid, command: &str) -> anyhow::Result<()> {
        let safe = bssh_gui_core::app_core::AppCore::sanitize_shell_prefill(command);
        if safe.is_empty() {
            anyhow::bail!("empty sanitized command");
        }
        let mut line = safe;
        line.push('\n');
        self.sessions.write_input(session_id, line.as_bytes())
    }

    fn read_tail(&self, session_id: Uuid, max_lines: usize) -> String {
        self.sessions.tail_lines(session_id, max_lines)
    }

    fn read_osc_state(&self, session_id: Uuid) -> ShellRunState {
        self.sessions.shell_state(session_id)
    }

    fn get_block_count(&self, session_id: Uuid) -> usize {
        self.sessions.block_count(session_id)
    }

    fn get_last_block(&self, session_id: Uuid) -> Option<CommandBlock> {
        self.sessions.last_command_block(session_id)
    }
}
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, Keystroke, ScrollHandle, Window, div,
    prelude::*, px,
};
use uuid::Uuid;

pub use self::panel::render_agent_panel;
use crate::app::BsshWorkspace;
use crate::app::helpers::{clipboard_for_paste, paste_into_field};
use crate::components::badges::{ghost_button, key_cap, pill_chip, status_dot};
use crate::components::text_input::{TextFieldState, render_text_field};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, shadow_island};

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

pub(super) const QUICK_ACTIONS: [(QuickAiAction, &str, &str); 5] = [
    (QuickAiAction::ExplainSelection, "Expliquer", "search"),
    (QuickAiAction::GenerateCommand, "Générer commande", "terminal"),
    (QuickAiAction::FixLastError, "Corriger erreur", "zap"),
    (QuickAiAction::SummarizeLogs, "Résumer logs", "clock"),
    (QuickAiAction::Ask, "Question libre", "cpu"),
];

pub(super) fn quick_action_default_prompt(action: QuickAiAction) -> &'static str {
    match action {
        QuickAiAction::ExplainSelection => "Explain the selected terminal output",
        QuickAiAction::GenerateCommand => "Generate a safe shell command for this host",
        QuickAiAction::FixLastError => "Diagnose and fix the last failed command",
        QuickAiAction::SummarizeLogs => "Summarize the recent terminal logs and anomalies",
        QuickAiAction::Ask => "What is the current state of this session?",
    }
}

pub(super) fn format_context_chip(ctx: &AgentContextSummary, has_selection: bool) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(4);
    if !ctx.host_label.trim().is_empty() {
        parts.push(ctx.host_label.clone());
    }
    if let Some(ref cwd) = ctx.cwd
        && !cwd.trim().is_empty()
    {
        let short = if cwd.chars().count() > 28 {
            let tail: String = cwd
                .chars()
                .rev()
                .take(26)
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            format!("…{tail}")
        } else {
            cwd.clone()
        };
        parts.push(short);
    }
    if has_selection {
        parts.push("sélection".to_string());
    } else if !ctx.source.trim().is_empty() {
        parts.push(ctx.source.clone());
    }
    if ctx.redacted_count > 0 {
        parts.push(format!("{} secrets masqués", ctx.redacted_count));
    } else {
        parts.push("0 secrets masqués".to_string());
    }
    parts.join(" · ")
}

fn fallback_context_summary(
    session: Option<&TerminalSessionSummary>,
    has_selection: bool,
) -> AgentContextSummary {
    let (host_label, cwd, source) = match session {
        Some(s) => (
            s.title.clone(),
            s.cwd.clone(),
            if has_selection {
                "sélection".to_string()
            } else if s.last_error_block.is_some() {
                "OSC 133".to_string()
            } else {
                "tail".to_string()
            },
        ),
        None => ("aucune session".to_string(), None, "—".to_string()),
    };
    AgentContextSummary {
        host_label,
        cwd,
        source,
        redacted_count: 0,
        shell_state: bssh_gui_core::osc::ShellRunState::Idle,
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
                self.core
                    .ai_control
                    .set_agent_target(parent_sid, AgentTarget::DedicatedAgentSession(Some(agent_sid)));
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

    /// Releases keyboard focus from every AI Assistant input back to the active terminal shell.
    pub(crate) fn clear_ai_assistant_focus(&mut self) {
        self.ai_assistant.palette_focused = false;
        self.ai_assistant.composer_focused = false;
        self.ai_assistant.onboarding_active_field = None;
        self.ai_assistant.approval_edit_focused = false;
        self.ai_assistant.approval_reframe_focused = false;
        self.ai_assistant.model_picker_open = false;
    }

    /// Keyboard routing for the inline AI palette, panel composer, approval card, and onboarding.
    pub(crate) fn route_ai_assistant_key(
        &mut self,
        ks: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // 1. Floating inline palette (`Ctrl+Shift+I` / `Cmd+Shift+I`).
        if self.ai_palette_open {
            match ks.key.as_str() {
                "escape" => {
                    self.ai_palette_open = false;
                    self.ai_assistant.palette_focused = false;
                    cx.notify();
                }
                "enter" => {
                    let prompt = self.ai_assistant.palette_field.value.clone();
                    let action = self.ai_assistant.palette_action;
                    self.submit_ai_turn(prompt, action, window, cx);
                    cx.notify();
                }
                _ => {
                    let clip = clipboard_for_paste(ks, cx);
                    if self.ai_assistant.palette_field.handle_key(ks, clip) {
                        cx.notify();
                    }
                }
            }
            return true;
        }

        if !self.ai_panel_open {
            return false;
        }

        if self.ai_assistant.model_picker_open && ks.key.as_str() == "escape" {
            self.ai_assistant.model_picker_open = false;
            cx.notify();
            return true;
        }

        // 2. Express onboarding fields inside the panel.
        if (self.ai_onboarding_forced
            || (self.core.ai_control.llm_backend.is_none() && !self.ai_onboarding_dismissed))
            && let Some(idx) = self.ai_assistant.onboarding_active_field
        {
            let preset = bayesian_ssh::services::ai::synthesis::LlmProviderPreset::ALL
                .get(self.llm_provider_kind)
                .copied()
                .unwrap_or(bayesian_ssh::services::ai::synthesis::LlmProviderPreset::Ollama);
            let field_count = if preset.needs_api_key_field() { 3 } else { 2 };
            match ks.key.as_str() {
                "escape" => {
                    self.ai_assistant.onboarding_active_field = None;
                    cx.notify();
                }
                "tab" => {
                    let next = if ks.modifiers.shift {
                        (idx + field_count - 1) % field_count
                    } else {
                        (idx + 1) % field_count
                    };
                    self.ai_assistant.onboarding_active_field = Some(next);
                    cx.notify();
                }
                "enter" => {
                    if self.save_llm_provider_settings() {
                        self.ai_assistant.onboarding_active_field = None;
                        self.ai_onboarding_forced = false;
                        self.ai_onboarding_dismissed = false;
                        self.core.ai_control.test_llm_connection_async();
                    }
                    cx.notify();
                }
                _ => {
                    let clip = clipboard_for_paste(ks, cx);
                    if self.llm_fields[idx.min(2)].handle_key(ks, clip) {
                        cx.notify();
                    }
                }
            }
            return true;
        }

        // 3. Inline editable command inside the Warp-style Approval Card.
        if self.ai_assistant.approval_edit_focused {
            match ks.key.as_str() {
                "escape" => {
                    self.ai_assistant.approval_edit_focused = false;
                    self.ai_assistant.approval_edit_open = false;
                    cx.notify();
                }
                "enter" => {
                    if let Some(sid) = self.core.active_session_id() {
                        let cmd = self.ai_assistant.approval_edit_field.value.trim().to_string();
                        if !cmd.is_empty() {
                            if let Err(err) =
                                self.core
                                    .ai_control
                                    .approve_pending_command(sid, Some(cmd), true)
                            {
                                self.push_toast_with_level(
                                    ToastLevel::Warning,
                                    format!("Command blocked: {err}"),
                                );
                            }
                            self.ai_assistant.approval_edit_open = false;
                            self.ai_assistant.approval_edit_focused = false;
                            self.wake_animations();
                        }
                    }
                    cx.notify();
                }
                _ => {
                    let clip = clipboard_for_paste(ks, cx);
                    if self.ai_assistant.approval_edit_field.handle_key(ks, clip) {
                        cx.notify();
                    }
                }
            }
            return true;
        }

        // 4. Short steering feedback input (`Recadrer`) inside the Approval Card.
        if self.ai_assistant.approval_reframe_focused {
            match ks.key.as_str() {
                "escape" => {
                    self.ai_assistant.approval_reframe_focused = false;
                    self.ai_assistant.approval_reframe_open = false;
                    cx.notify();
                }
                "enter" => {
                    if let Some(sid) = self.core.active_session_id() {
                        let feedback = self
                            .ai_assistant
                            .approval_reframe_field
                            .value
                            .trim()
                            .to_string();
                        if !feedback.is_empty() {
                            self.core.ai_control.reframe_pending_command(sid, feedback);
                            self.ai_assistant.approval_reframe_field.clear();
                            self.ai_assistant.approval_reframe_open = false;
                            self.ai_assistant.approval_reframe_focused = false;
                            self.wake_animations();
                        }
                    }
                    cx.notify();
                }
                _ => {
                    let clip = clipboard_for_paste(ks, cx);
                    if self
                        .ai_assistant
                        .approval_reframe_field
                        .handle_key(ks, clip)
                    {
                        cx.notify();
                    }
                }
            }
            return true;
        }

        // 5. Multi-turn panel composer input.
        if self.ai_assistant.composer_focused {
            match ks.key.as_str() {
                "escape" => {
                    self.ai_assistant.composer_focused = false;
                    cx.notify();
                }
                "enter" => {
                    let prompt = self.ai_assistant.composer_field.value.clone();
                    if !prompt.trim().is_empty() {
                        self.submit_ai_turn(prompt, QuickAiAction::Ask, window, cx);
                    }
                    cx.notify();
                }
                _ => {
                    let clip = clipboard_for_paste(ks, cx);
                    if self.ai_assistant.composer_field.handle_key(ks, clip) {
                        cx.notify();
                    }
                }
            }
            return true;
        }

        // Do not hijack Enter/Escape globally when the user is working in the terminal shell.
        false
    }

    pub(crate) fn paste_ai_assistant_field(&mut self, text: String) -> bool {
        if self.ai_palette_open && self.ai_assistant.palette_focused {
            paste_into_field(&mut self.ai_assistant.palette_field, text);
            return true;
        }
        if self.ai_panel_open {
            if let Some(idx) = self.ai_assistant.onboarding_active_field {
                paste_into_field(&mut self.llm_fields[idx.min(2)], text);
                return true;
            }
            if self.ai_assistant.approval_edit_focused {
                paste_into_field(&mut self.ai_assistant.approval_edit_field, text);
                return true;
            }
            if self.ai_assistant.approval_reframe_focused {
                paste_into_field(&mut self.ai_assistant.approval_reframe_field, text);
                return true;
            }
            if self.ai_assistant.composer_focused {
                paste_into_field(&mut self.ai_assistant.composer_field, text);
                return true;
            }
        }
        false
    }

    pub(crate) fn dismiss_ai_assistant_focus(&mut self) -> bool {
        if self.ai_palette_open {
            self.ai_palette_open = false;
            self.ai_assistant.palette_focused = false;
            return true;
        }
        if self.ai_panel_open {
            if self.ai_assistant.model_picker_open {
                self.ai_assistant.model_picker_open = false;
                return true;
            }
            if self.ai_assistant.onboarding_active_field.is_some() {
                self.ai_assistant.onboarding_active_field = None;
                return true;
            }
            if self.ai_assistant.approval_edit_focused {
                self.ai_assistant.approval_edit_focused = false;
                self.ai_assistant.approval_edit_open = false;
                return true;
            }
            if self.ai_assistant.approval_reframe_focused {
                self.ai_assistant.approval_reframe_focused = false;
                self.ai_assistant.approval_reframe_open = false;
                return true;
            }
            if self.ai_assistant.composer_focused {
                self.ai_assistant.composer_focused = false;
                return true;
            }
        }
        false
    }
}

/// Renders the compact floating Quick Inline AI Palette (`Ctrl+Shift+I` / `Cmd+Shift+I`).
pub fn render_ai_palette(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> Option<AnyElement> {
    if !ws.ai_palette_open {
        return None;
    }

    let hover_wash = tokens.hover_wash();
    let active_sid = ws.core.active_session_id();
    let session = ws.active_session();
    let has_selection = ws
        .ai_assistant
        .attached_selection
        .as_ref()
        .is_some_and(|(sid, txt)| active_sid == Some(*sid) && !txt.is_empty());

    let ctx_summary = active_sid
        .and_then(|sid| ws.core.ai_control.agent_session_state(sid).context_summary)
        .unwrap_or_else(|| fallback_context_summary(session.as_ref(), has_selection));
    let ctx_label = format_context_chip(&ctx_summary, has_selection);
    let provider_label = ws.core.ai_control.llm_backend_label();
    let offline = ws.core.ai_control.llm_backend.is_none();

    let mut action_row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0));
    for (idx, (action, label, icon_name)) in QUICK_ACTIONS.into_iter().enumerate() {
        let selected = ws.ai_assistant.palette_action == action;
        action_row = action_row.child(
            div()
                .id(("ai-palette-action", idx))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .h(px(26.0))
                .px(px(9.0))
                .rounded_full()
                .bg(if selected {
                    tokens.tint(tokens.ai_amber, 0.16)
                } else {
                    tokens.tint(tokens.bg_base, 0.65)
                })
                .border_1()
                .border_color(if selected {
                    tokens.tint(tokens.ai_amber, 0.44)
                } else {
                    tokens.border_subtle
                })
                .text_size(px(11.0))
                .font_weight(if selected {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if selected {
                    tokens.ai_amber
                } else {
                    tokens.text_secondary
                })
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    this.ai_assistant.palette_action = action;
                    let prompt = this.ai_assistant.palette_field.value.clone();
                    this.submit_ai_turn(prompt, action, window, cx);
                    cx.notify();
                }))
                .child(icon(
                    icon_name,
                    11.5,
                    if selected {
                        tokens.ai_amber
                    } else {
                        tokens.text_muted
                    },
                ))
                .child(label),
        );
    }

    let sel_preview = ws
        .ai_assistant
        .attached_selection
        .as_ref()
        .filter(|(sid, _)| active_sid == Some(*sid))
        .map(|(_, text)| {
            let line_count = text.lines().count().max(1);
            let single = text.lines().next().unwrap_or("").trim();
            let snippet = if single.chars().count() > 54 {
                format!("{}…", single.chars().take(52).collect::<String>())
            } else {
                single.to_string()
            };
            format!("{line_count} ligne(s): {snippet}")
        });

    let palette = div()
        .id("ai-inline-palette")
        .occlude()
        .absolute()
        .bottom(px(86.0))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .px(px(20.0))
        .child(
            div()
                .w(px(620.0))
                .max_w_full()
                .flex()
                .flex_col()
                .gap(px(9.0))
                .p(px(13.0))
                .rounded(px(14.0))
                .bg(tokens.bg_elevated)
                .border_1()
                .border_color(tokens.tint(tokens.ai_amber, 0.36))
                .shadow(shadow_island())
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(7.0))
                                .min_w_0()
                                .child(status_dot(
                                    if offline {
                                        tokens.text_muted
                                    } else {
                                        tokens.ai_amber
                                    },
                                    6.0,
                                ))
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_primary)
                                        .child("Assistant IA"),
                                )
                                .child(pill_chip(
                                    if offline {
                                        "Mode hors-ligne".to_string()
                                    } else {
                                        provider_label
                                    },
                                    if offline {
                                        tokens.text_muted
                                    } else {
                                        tokens.ai_amber
                                    },
                                    tokens,
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .child(key_cap("Enter", tokens))
                                .child(key_cap("Esc", tokens))
                                .child(
                                    ghost_button(
                                        "ai-palette-open-panel",
                                        "Panneau",
                                        tokens.text_secondary,
                                        tokens,
                                    )
                                    .on_click(cx.listener(
                                        |this, _ev, window, cx| {
                                            this.ai_palette_open = false;
                                            this.ai_assistant.palette_focused = false;
                                            this.ai_panel_open = true;
                                            this.ai_assistant.composer_focused = true;
                                            window.focus(&this.focus_handle, cx);
                                            cx.notify();
                                        },
                                    )),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(div().flex_1().min_w_0().child(
                            render_text_field(
                                "ai-palette-input",
                                &ws.ai_assistant.palette_field,
                                ws.ai_assistant.palette_focused,
                                Some("terminal"),
                                tokens,
                            )
                            .on_click(cx.listener(|this, _ev, window, cx| {
                                this.ai_assistant.palette_focused = true;
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            })),
                        )),
                )
                .when_some(sel_preview, |el, preview| {
                    el.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .px(px(9.0))
                            .py(px(4.5))
                            .rounded(px(7.0))
                            .bg(tokens.bg_base)
                            .border_1()
                            .border_color(tokens.border_subtle)
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.5))
                                    .text_color(tokens.accent_sage)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(preview),
                            )
                            .child(
                                div()
                                    .id("ai-palette-clear-sel")
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _ev, _window, cx| {
                                        this.ai_assistant.attached_selection = None;
                                        cx.notify();
                                    }))
                                    .child(icon("x", 11.5, tokens.text_muted)),
                            ),
                    )
                })
                .child(action_row)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .pt(px(2.0))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.0))
                                .text_color(tokens.text_muted)
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(ctx_label),
                        ),
                ),
        );

    Some(palette.into_any_element())
}
