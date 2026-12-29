//! `Render` implementation, stage switcher, action bindings, and floating overlays for `BsshWorkspace`.

mod diagnosis;
mod stage;

use std::sync::Arc;
use std::time::Instant;

use bssh_gui_core::events::WorkspaceMode;
use bssh_gui_core::sftp::TransferStatus;
use gpui::{
    Context, ImageSource, MouseButton, MouseMoveEvent, ObjectFit, Window, div, img, prelude::*, px,
};

use self::stage::attach_action_handlers;
use super::BsshWorkspace;
use crate::components::dock::{DOCK_COLLAPSED_RESERVE_PX, render_dock};
use crate::components::overlays::{
    render_active_overlay, render_add_host_modal, render_confirm_modal,
};
use crate::components::resize_handle::{ResizeAxis, ResizeTarget, col_resize_handle};
use crate::components::terminal_context_menu::render_terminal_context_menu;
use crate::components::toast::render_toast_stack;
use crate::components::top_bar::render_top_bar;
use crate::components::window_chrome::render_window_resize_edges;
use crate::components::workspace_switcher::render_workspace_switcher;
use crate::theme_bridge::{FONT_UI, PaletteTokens};
use crate::views::onboarding::render_onboarding;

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

        let panel_opt = if self.ai_panel_open
            && matches!(self.core.mode, WorkspaceMode::Focus | WorkspaceMode::Canvas)
        {
            crate::app::ai_assistant::render_agent_panel(self, &tokens, cx)
        } else {
            None
        };

        let stage_body = if let Some(panel) = panel_opt {
            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .overflow_hidden()
                        .child(self.render_stage(&tokens, cx)),
                )
                .child(col_resize_handle(
                    "ai-assistant-resize",
                    ResizeTarget::AiAssistantCol,
                    self,
                    &tokens,
                    cx,
                ))
                .child(panel)
                .into_any_element()
        } else {
            self.render_stage(&tokens, cx)
        };

        let stage = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .w_full()
            .pb(px(DOCK_COLLAPSED_RESERVE_PX))
            .overflow_hidden()
            .child(stage_body);

        let root = div()
            .id("bssh-workspace-root")
            .track_focus(&self.focus_handle)
            .key_context("BsshWorkspace");
        let mut root = attach_action_handlers(root, cx)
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
        if let Some(ai_palette) = crate::app::ai_assistant::render_ai_palette(self, &tokens, cx) {
            root = root.child(ai_palette);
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
