//! `Render` implementation, stage switcher, action bindings, and floating overlays for `BsshWorkspace`.

use std::sync::Arc;
use std::time::Instant;

use bssh_gui_core::events::{OverlayKind, ToastLevel, WorkspaceMode};
use bssh_gui_core::sftp::TransferStatus;
use gpui::{
    AnyElement, Context, FontWeight, ImageSource, MouseButton, MouseMoveEvent, ObjectFit, Window,
    div, img, prelude::*, px,
};

use super::helpers::extract_inline_command;
use super::{
    BsshWorkspace, ClearTerminalScrollback, CloseActiveSession, CloseOverlay,
    CopyTerminalSelection, DetachActiveSession, FindInTerminal, ModeAiJail, ModeCanvas, ModeFiles,
    ModeFleet, ModeFocus, ModeReplay, ModeSettings, ModeTrust, NewLocalShell, PasteToTerminal,
    ResetZoomTerminal, SelectAllTerminal, ToggleSidebar, ToggleSpotlight, ZoomInTerminal,
    ZoomOutTerminal,
};
use crate::components::badges::{ghost_button, pill_chip, risk_badge, section_eyebrow};
use crate::components::dock::{DOCK_COLLAPSED_RESERVE_PX, render_dock};
use crate::components::overlays::{
    render_active_overlay, render_add_host_modal, render_confirm_modal,
};
use crate::components::resize_handle::ResizeAxis;
use crate::components::terminal_context_menu::render_terminal_context_menu;
use crate::components::toast::render_toast_stack;
use crate::components::top_bar::render_top_bar;
use crate::components::window_chrome::render_window_resize_edges;
use crate::components::workspace_switcher::render_workspace_switcher;
use crate::theme_bridge::{FONT_MONO, FONT_UI, PaletteTokens, shadow_island};
use crate::views::ai_jail::render_ai_jail;
use crate::views::files::render_files;
use crate::views::fleet::render_fleet;
use crate::views::mission_control::render_mission_control;
use crate::views::onboarding::render_onboarding;
use crate::views::replay::render_replay;
use crate::views::settings::render_settings;
use crate::views::terminal_focus::render_terminal_focus;
use crate::views::trust::render_trust;

impl BsshWorkspace {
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
            card = card
                .child(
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
                )
                .child(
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
                                        this.push_toast(
                                            "Pre-filled suggested fix (not auto-executed)",
                                        );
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

    fn clear_transient_focus(&mut self) {
        self.clear_all_field_focus();
    }
}

impl Render for BsshWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t_render = Instant::now();
        let viewport_w = window.viewport_size().width.as_f32();
        if viewport_w > 100.0 {
            self.last_viewport_width = viewport_w;
        }

        let desired_dock = if self.dock_hovered || self.core.settings.dock_always_expanded {
            1.0
        } else {
            0.0
        };
        if (self.motion.dock_expand.target - desired_dock).abs() > f32::EPSILON {
            self.motion.dock_expand.set_target(desired_dock);
            self.wake_animations();
        }
        if self.replay_playing
            || (self.core.mode == WorkspaceMode::Trust && self.core.trust.snapshot().scan.running)
            || (self.core.mode == WorkspaceMode::Files && {
                let s = self.core.remote_sftp.snapshot();
                s.loading
                    || s.transfers.iter().any(|t| {
                        matches!(t.status, TransferStatus::Pending | TransferStatus::Running)
                    })
            })
        {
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
                this.editing_host_id = None;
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
            .on_key_down(cx.listener(Self::handle_key_down))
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
        if self.pending_confirm.is_some() {
            root = root.child(render_confirm_modal(self, &tokens, cx));
        }
        if let Some(diag_card) = self.render_diagnosis_card(&tokens, cx) {
            root = root.child(diag_card);
        }
        if let Some(toast_stack) = render_toast_stack(self, &tokens, cx) {
            root = root.child(toast_stack);
        }
        if let Some(menu_state) = self.term_context_menu.as_ref() {
            let session_id = menu_state.session_id;
            let entity_action = cx.entity();
            let entity_dismiss = cx.entity();
            root = root.child(render_terminal_context_menu(
                menu_state,
                window.viewport_size(),
                &tokens,
                move |action, window, cx| {
                    entity_action.update(cx, |this, cx| {
                        this.execute_terminal_menu_action(session_id, action, window, cx);
                        cx.notify();
                    });
                },
                move |_window, cx| {
                    entity_dismiss.update(cx, |this, cx| {
                        this.dismiss_terminal_context_menu();
                        cx.notify();
                    });
                },
            ));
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
