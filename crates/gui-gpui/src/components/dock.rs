//! Penpot Floating Adaptive Pill Dock with silky 60fps hover-to-expand morphing.
//!
//! Renders the user's pinned dock items from `ws.core.settings.effective_dock_items()`,
//! supporting both workspace mode switches and quick overlays (`Tunnels`, `Snippets`,
//! `PairOps`), live status dots, and a pin/unpin button to keep the dock permanently open.

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use bssh_gui_core::pair_client::PairConnectionStatus;
use bssh_gui_core::settings_store::DockItemId;
use gpui::{AnyElement, Context, FontWeight, Rgba, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::status_dot;
use crate::components::motion::{ease_out_cubic, lerp};
use crate::components::tooltip::text_tooltip;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, shadow_island};

/// Vertical bottom clearance reserved on the workspace stage for the collapsed dock pill.
pub const DOCK_COLLAPSED_RESERVE_PX: f32 = 34.0;

/// Vertical bottom clearance reserved on the workspace stage when the dock is pinned open.
pub const DOCK_EXPANDED_RESERVE_PX: f32 = 74.0;

#[derive(Clone, Copy)]
enum DockTarget {
    Mode(WorkspaceMode),
    Overlay(OverlayKind),
}

struct DockMeta {
    target: DockTarget,
    label: &'static str,
    icon_name: &'static str,
}

fn dock_item_meta(item: DockItemId) -> DockMeta {
    match item {
        DockItemId::Canvas => DockMeta {
            target: DockTarget::Mode(WorkspaceMode::Canvas),
            label: "Canvas",
            icon_name: "terminal",
        },
        DockItemId::Focus => DockMeta {
            target: DockTarget::Mode(WorkspaceMode::Focus),
            label: "Focus",
            icon_name: "columns",
        },
        DockItemId::Fleet => DockMeta {
            target: DockTarget::Mode(WorkspaceMode::Fleet),
            label: "Fleet",
            icon_name: "globe",
        },
        DockItemId::Files => DockMeta {
            target: DockTarget::Mode(WorkspaceMode::Files),
            label: "Files",
            icon_name: "folder",
        },
        DockItemId::Tunnels => DockMeta {
            target: DockTarget::Overlay(OverlayKind::Tunnels),
            label: "Tunnels",
            icon_name: "network",
        },
        DockItemId::Snippets => DockMeta {
            target: DockTarget::Overlay(OverlayKind::Snippets),
            label: "Snippets",
            icon_name: "zap",
        },
        DockItemId::PairOps => DockMeta {
            target: DockTarget::Overlay(OverlayKind::PairOps),
            label: "Pair Ops",
            icon_name: "users",
        },
        DockItemId::AiJail => DockMeta {
            target: DockTarget::Mode(WorkspaceMode::AiJail),
            label: "AI Jail",
            icon_name: "cpu",
        },
        DockItemId::Trust => DockMeta {
            target: DockTarget::Mode(WorkspaceMode::Trust),
            label: "Trust",
            icon_name: "shield",
        },
        DockItemId::Replay => DockMeta {
            target: DockTarget::Mode(WorkspaceMode::Replay),
            label: "Replay",
            icon_name: "play",
        },
        DockItemId::Scheduler => DockMeta {
            target: DockTarget::Mode(WorkspaceMode::Scheduler),
            label: "Scheduler",
            icon_name: "clock",
        },
        DockItemId::Settings => DockMeta {
            target: DockTarget::Mode(WorkspaceMode::Settings),
            label: "Settings",
            icon_name: "settings",
        },
    }
}

fn mode_pill_label(mode: WorkspaceMode) -> &'static str {
    match mode {
        WorkspaceMode::Canvas => "CANVAS",
        WorkspaceMode::Focus => "FOCUS",
        WorkspaceMode::Fleet => "FLEET",
        WorkspaceMode::Files => "FILES",
        WorkspaceMode::AiJail => "AI JAIL",
        WorkspaceMode::Trust => "TRUST",
        WorkspaceMode::Replay => "REPLAY",
        WorkspaceMode::Scheduler => "SCHEDULER",
        WorkspaceMode::Settings => "SETTINGS",
    }
}

/// Renders the floating bottom dock overlay driven by user-configured `effective_dock_items()`.
pub fn render_dock(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let items = ws.core.settings.effective_dock_items();
    let has_focus_item = items.contains(&DockItemId::Focus);
    let pinned_open = ws.core.settings.dock_always_expanded;

    let ai_snap = ws.core.ai_control.snapshot();
    let pending_ai = ai_snap.approvals.len()
        + ai_snap.handoffs.len()
        + ws.core
            .ai_proposals
            .iter()
            .filter(|p| p.approved.is_none())
            .count();
    let any_active_tunnel = ws
        .core
        .tunnels
        .iter()
        .any(|t| t.active || ws.core.live_tunnels.is_active(t.id));
    let pair_active = ws.core.pair_ops.state().active
        || matches!(
            ws.core.pair_client.status(),
            PairConnectionStatus::Connected { .. }
        );

    let t = if pinned_open {
        1.0
    } else {
        ease_out_cubic(ws.motion.dock_expand.value.clamp(0.0, 1.0))
    };

    let max_dock_w = (ws.last_viewport_width - 28.0).clamp(240.0, 920.0);
    let expanded_w =
        (items.len() as f32 * 76.0 + items.len().saturating_sub(1) as f32 * 4.0 + 24.0)
            .clamp(240.0, max_dock_w);
    let shell_w = lerp(234.0, expanded_w, t);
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
            if this.core.settings.dock_always_expanded {
                return;
            }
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
            .gap(px(4.0))
            .opacity(items_opacity);

        for (idx, item) in items.into_iter().enumerate() {
            let meta = dock_item_meta(item);
            let is_active = match meta.target {
                DockTarget::Mode(WorkspaceMode::Canvas) if !has_focus_item => {
                    matches!(ws.core.mode, WorkspaceMode::Canvas | WorkspaceMode::Focus)
                }
                DockTarget::Mode(mode) => ws.core.mode == mode,
                DockTarget::Overlay(overlay) => ws.core.overlay == overlay,
            };
            let badge_dot: Option<Rgba> = match item {
                DockItemId::AiJail if pending_ai > 0 => Some(tokens.ai_amber),
                DockItemId::Tunnels if any_active_tunnel => Some(tokens.status_ok),
                DockItemId::PairOps if pair_active => Some(tokens.accent_sage),
                DockItemId::Scheduler if ws.core.scheduler_snapshot.running_count > 0 => {
                    Some(tokens.ai_amber)
                }
                DockItemId::Scheduler if ws.core.scheduler_snapshot.latest_failed => {
                    Some(tokens.status_err)
                }
                _ => None,
            };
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
                .child(icon(meta.icon_name, 15.0, icon_color));
            if let Some(dot_color) = badge_dot {
                icon_slot = icon_slot.child(
                    div()
                        .absolute()
                        .top(px(-1.0))
                        .right(px(-5.0))
                        .child(status_dot(dot_color, 5.0)),
                );
            }

            row = row.child(
                div()
                    .id(("dock-mode-btn", idx))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .flex_1()
                    .min_w(px(52.0))
                    .max_w(px(74.0))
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
                        this.workspace_switcher_open = false;
                        this.motion.switcher_open.set_target(0.0);
                        this.add_host_open = false;
                        this.fleet_search_focused = false;
                        match meta.target {
                            DockTarget::Mode(mode) => {
                                if matches!(mode, WorkspaceMode::Trust) {
                                    this.core.refresh_local_ssh_keys();
                                } else if matches!(mode, WorkspaceMode::AiJail) {
                                    let ws_name = this.core.active_workspace.clone();
                                    this.core.ai_control.refresh_for_workspace(&ws_name);
                                } else if matches!(mode, WorkspaceMode::Scheduler) {
                                    this.core.refresh_scheduler();
                                }
                                this.core.set_mode(mode);
                                this.core.set_overlay(OverlayKind::None);
                            }
                            DockTarget::Overlay(overlay) => {
                                this.toggle_overlay(overlay);
                            }
                        }
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    }))
                    .child(icon_slot)
                    .child(
                        div()
                            .text_size(px(10.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(label_color)
                            .whitespace_nowrap()
                            .child(meta.label),
                    ),
            );
        }

        row = row
            .child(
                div()
                    .w(px(1.0))
                    .h(px(22.0))
                    .bg(tokens.dock_border())
                    .flex_shrink_0(),
            )
            .child(
                div()
                    .id("dock-pin-toggle")
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(26.0))
                    .h(px(26.0))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(if pinned_open {
                        tokens.tint(tokens.accent_sage, 0.16)
                    } else {
                        tokens.tint(tokens.text_primary, 0.0)
                    })
                    .border_1()
                    .border_color(if pinned_open {
                        tokens.tint(tokens.accent_sage, 0.36)
                    } else {
                        tokens.tint(tokens.text_primary, 0.0)
                    })
                    .cursor_pointer()
                    .tooltip(text_tooltip(
                        if pinned_open {
                            "Unpin dock (auto-hide)"
                        } else {
                            "Pin dock open"
                        },
                        tokens,
                    ))
                    .hover(move |s| s.bg(hover_wash))
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        let next = !this.core.settings.dock_always_expanded;
                        this.core.settings.dock_always_expanded = next;
                        this.dock_hovered = next;
                        this.motion
                            .dock_expand
                            .set_target(if next { 1.0 } else { 0.0 });
                        this.persist_settings();
                        this.wake_animations();
                        cx.notify();
                    }))
                    .child(icon(
                        "dock-in",
                        13.0,
                        if pinned_open {
                            tokens.accent_sage
                        } else {
                            tokens.text_muted
                        },
                    )),
            );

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
