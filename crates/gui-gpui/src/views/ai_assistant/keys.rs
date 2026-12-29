//! Keyboard routing, paste handling, and focus dismissal for the AI Assistant UI.

use bssh_gui_core::ai_control::QuickAiAction;
use bssh_gui_core::events::ToastLevel;
use gpui::{Context, Keystroke, Window};

use crate::app::BsshWorkspace;
use crate::app::helpers::{clipboard_for_paste, paste_into_field};

impl BsshWorkspace {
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
                        let cmd = self
                            .ai_assistant
                            .approval_edit_field
                            .value
                            .trim()
                            .to_string();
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
