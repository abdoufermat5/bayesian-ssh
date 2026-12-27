//! Penpot Floating 6-Mode Pill Dock with silky 60fps hover-to-expand morphing across all modes.
//!
//! Morphs smoothly from the compact bottom pill (`232×26px`) into the full 6-mode floating
//! pill dock (`568×56px`) on hover using `MotionState::dock_expand` (`ease_out_cubic`),
//! floating upward as an overlay without reflowing terminal grids.

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::status_dot;
use crate::components::motion::{ease_out_cubic, lerp};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, shadow_island};

struct DockItem {
    mode: WorkspaceMode,
    label: &'static str,
    icon_name: &'static str,
}

const DOCK_ITEMS: [DockItem; 6] = [
    DockItem {
        mode: WorkspaceMode::Canvas,
        label: "Canvas",
        icon_name: "terminal",
    },
    DockItem {
        mode: WorkspaceMode::Fleet,
        label: "Fleet",
        icon_name: "globe",
    },
    DockItem {
        mode: WorkspaceMode::Files,
        label: "Files",
        icon_name: "folder",
    },
    DockItem {
        mode: WorkspaceMode::AiJail,
        label: "AI Jail",
        icon_name: "sparkles",
    },
    DockItem {
        mode: WorkspaceMode::Trust,
        label: "Trust",
        icon_name: "shield",
    },
    DockItem {
        mode: WorkspaceMode::Replay,
        label: "Replay",
        icon_name: "play",
    },
];

/// Vertical bottom clearance reserved on the workspace stage for the collapsed dock pill.
pub const DOCK_COLLAPSED_RESERVE_PX: f32 = 34.0;

fn mode_pill_label(mode: WorkspaceMode) -> &'static str {
    match mode {
        WorkspaceMode::Canvas => "CANVAS",
        WorkspaceMode::Focus => "FOCUS",
        WorkspaceMode::Fleet => "FLEET",
        WorkspaceMode::Files => "FILES",
        WorkspaceMode::AiJail => "AI JAIL",
        WorkspaceMode::Trust => "TRUST",
        WorkspaceMode::Replay => "REPLAY",
        WorkspaceMode::Settings => "SETTINGS",
    }
}

/// Renders the floating bottom dock overlay with smooth eased morphing on hover.
pub fn render_dock(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let ai_snap = ws.core.ai_control.snapshot();
    let pending_ai = ai_snap.approvals.len()
        + ai_snap.handoffs.len()
        + ws.core
            .ai_proposals
            .iter()
            .filter(|p| p.approved.is_none())
            .count();

    let raw_t = ws.motion.dock_expand.value.clamp(0.0, 1.0);
    let t = ease_out_cubic(raw_t);

    // Smoothly morph container geometry from compact pill -> full 6-mode dock.
    let shell_w = lerp(234.0, 568.0, t);
    let shell_h = lerp(25.0, 56.0, t);
    let bottom_pad = lerp(10.0, 14.0, t);
    let border_accent = if t > 0.1 {
        tokens.tint(tokens.accent_sage, lerp(0.14, 0.30, t))
    } else {
        tokens.dock_border()
    };

    // Persistent bottom-edge hover trigger sensor (Fitts's Law).
    let dock_sensor = div()
        .id("floating-dock-shell")
        .occlude()
        .flex()
        .items_end()
        .justify_center()
        .pt(px(8.0))
        .pb(px(bottom_pad))
        .px(px(14.0))
        .on_hover(cx.listener(|this, hovered: &bool, _window, cx| {
            // Suppress dock expansion while actively dragging a resize splitter or inside a modal.
            let allow = this.active_resize.is_none()
                && !this.onboarding_open
                && !this.add_host_open
                && this.core.overlay == OverlayKind::None;
            let next = allow && *hovered;
            if this.dock_hovered != next {
                this.dock_hovered = next;
                this.motion
                    .dock_expand
                    .set_target(if next { 1.0 } else { 0.0 });
                this.wake_animations();
                cx.notify();
            }
        }));

    let inner_content = if t < 0.38 {
        let pill_opacity = (1.0 - t / 0.38).clamp(0.0, 1.0);
        let mut pill_row = div()
            .id("floating-dock-collapsed")
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .size_full()
            .px(px(14.0))
            .opacity(pill_opacity)
            .cursor_pointer()
            .on_click(cx.listener(|this, _ev, _window, cx| {
                this.dock_hovered = true;
                this.motion.dock_expand.set_target(1.0);
                this.wake_animations();
                cx.notify();
            }))
            .child(
                div()
                    .w(px(lerp(28.0, 42.0, t)))
                    .h(px(3.5))
                    .rounded_full()
                    .bg(tokens.accent_sage)
                    .flex_shrink_0(),
            )
            .child(
                div()
                    .font_family(FONT_MONO)
                    .text_size(px(9.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(tokens.text_muted)
                    .whitespace_nowrap()
                    .child(format!(
                        "{} · Hover for Dock",
                        mode_pill_label(ws.core.mode)
                    )),
            );

        if pending_ai > 0 {
            pill_row = pill_row.child(status_dot(tokens.ai_amber, 5.5));
        }

        pill_row.into_any_element()
    } else {
        let items_opacity = ((t - 0.38) / 0.62).clamp(0.0, 1.0);
        let settle_offset = lerp(5.0, 0.0, items_opacity);
        let hover_wash = tokens.hover_wash();

        let mut row = div()
            .id("floating-dock-expanded")
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .size_full()
            .px(px(10.0))
            .pt(px(settle_offset))
            .gap(px(6.0))
            .opacity(items_opacity);

        for (idx, item) in DOCK_ITEMS.iter().enumerate() {
            let mode = item.mode;
            let is_active = match mode {
                WorkspaceMode::Canvas => {
                    matches!(ws.core.mode, WorkspaceMode::Canvas | WorkspaceMode::Focus)
                }
                other => ws.core.mode == other,
            };
            let is_ai = matches!(mode, WorkspaceMode::AiJail);
            let icon_color = if is_active {
                tokens.accent_sage
            } else {
                tokens.text_muted
            };
            let label_color = if is_active {
                tokens.text_primary
            } else {
                tokens.text_muted
            };

            let mut icon_slot = div()
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .child(icon(item.icon_name, 15.0, icon_color));

            if is_ai && pending_ai > 0 {
                icon_slot = icon_slot.child(
                    div()
                        .absolute()
                        .top(px(-1.0))
                        .right(px(-5.0))
                        .child(status_dot(tokens.ai_amber, 5.0)),
                );
            }

            row = row.child(
                div()
                    .id(("dock-mode-btn", idx))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .w(px(86.0))
                    .h(px(44.0))
                    .gap(px(3.0))
                    .rounded_full()
                    .bg(if is_active {
                        tokens.dock_active_bg()
                    } else {
                        tokens.tint(tokens.text_primary, 0.0)
                    })
                    .border_1()
                    .border_color(if is_active {
                        tokens.dock_border()
                    } else {
                        tokens.tint(tokens.text_primary, 0.0)
                    })
                    .cursor_pointer()
                    .hover(move |s| if is_active { s } else { s.bg(hover_wash) })
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        if matches!(mode, WorkspaceMode::Trust) {
                            this.core.refresh_local_ssh_keys();
                        } else if matches!(mode, WorkspaceMode::AiJail) {
                            let ws_name = this.core.active_workspace.clone();
                            this.core.ai_control.refresh_for_workspace(&ws_name);
                        }
                        this.core.set_mode(mode);
                        this.core.set_overlay(OverlayKind::None);
                        this.workspace_switcher_open = false;
                        this.motion.switcher_open.set_target(0.0);
                        this.add_host_open = false;
                        this.fleet_search_focused = false;
                        this.ai_sandbox_focused = false;
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    }))
                    .child(icon_slot)
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(label_color)
                            .whitespace_nowrap()
                            .child(item.label),
                    ),
            );
        }

        row.into_any_element()
    };

    let morphed_pill = div()
        .w(px(shell_w))
        .h(px(shell_h))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(tokens.dock_bg())
        .border_1()
        .border_color(border_accent)
        .shadow(shadow_island())
        .overflow_hidden()
        .child(inner_content);

    div()
        .absolute()
        .bottom_0()
        .left_0()
        .right_0()
        .flex()
        .items_end()
        .justify_center()
        .child(dock_sensor.child(morphed_pill))
        .into_any_element()
}
