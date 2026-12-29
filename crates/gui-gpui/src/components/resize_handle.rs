//! Reusable drag-to-resize split handles and layout split state for workspace panels.
//!
//! Supports both horizontal (left/right column) and vertical (top/bottom stack) dividers
//! with quiet-luxury visual grips, smooth drag clamping, and double-click reset to defaults.

use gpui::{
    AnyElement, Context, MouseButton, MouseDownEvent, Pixels, Point, Size, div, prelude::*, px,
};

use crate::app::BsshWorkspace;
use crate::theme_bridge::PaletteTokens;

/// Persisted in-memory panel split sizes and ratios across all multi-pane views.
#[derive(Clone, Copy, Debug)]
pub struct LayoutSplits {
    /// Mission Control (`02.A`) left column width in logical pixels.
    pub mc_left_width: f32,
    /// Mission Control (`02.A`) top Live Topology card share of left column height (`0.0..1.0`).
    pub mc_topology_ratio: f32,
    /// Terminal Focus (`02.B`) `2P` left pane width ratio (`0.0..1.0`).
    pub focus_2p_ratio: f32,
    /// Terminal Focus (`02.B`) `3P` left primary column width ratio (`0.0..1.0`).
    pub focus_3p_col_ratio: f32,
    /// Terminal Focus (`02.B`) `3P` top-right pane height ratio (`0.0..1.0`).
    pub focus_3p_row_ratio: f32,
    /// Dual-Pane Files local browser width ratio (`0.0..1.0`).
    pub files_split_ratio: f32,
    /// AI Jail proposal queue column width in logical pixels.
    pub ai_queue_width: f32,
    /// Replay recordings sidebar width in logical pixels.
    pub replay_list_width: f32,
    /// Fleet contextual Parallel Batch right panel width in logical pixels.
    pub fleet_batch_width: f32,
    /// AI Assistant right-docked side panel width in logical pixels.
    pub ai_panel_width: f32,
}

impl Default for LayoutSplits {
    fn default() -> Self {
        Self {
            mc_left_width: 448.0,
            mc_topology_ratio: 0.53,
            focus_2p_ratio: 0.50,
            focus_3p_col_ratio: 0.56,
            focus_3p_row_ratio: 0.50,
            files_split_ratio: 0.50,
            ai_queue_width: 300.0,
            replay_list_width: 290.0,
            fleet_batch_width: 310.0,
            ai_panel_width: 400.0,
        }
    }
}

/// Identifies which panel splitter is currently being dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeTarget {
    MissionControlCol,
    MissionControlLeftRow,
    FocusTwoPaneCol,
    FocusThreePaneCol,
    FocusThreePaneRightRow,
    FilesCol,
    AiQueueCol,
    ReplayListCol,
    FleetBatchCol,
    AiAssistantCol,
}

/// Orientation of a resize divider handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeAxis {
    Horizontal,
    Vertical,
}

impl ResizeTarget {
    /// Returns the drag axis (`Horizontal` resizes width, `Vertical` resizes height).
    pub const fn axis(self) -> ResizeAxis {
        match self {
            Self::MissionControlLeftRow | Self::FocusThreePaneRightRow => ResizeAxis::Vertical,
            Self::MissionControlCol
            | Self::FocusTwoPaneCol
            | Self::FocusThreePaneCol
            | Self::FilesCol
            | Self::AiQueueCol
            | Self::ReplayListCol
            | Self::FleetBatchCol
            | Self::AiAssistantCol => ResizeAxis::Horizontal,
        }
    }
}

/// Active pointer-drag session for a panel resize splitter.
#[derive(Clone, Copy, Debug)]
pub struct ActiveResize {
    pub target: ResizeTarget,
    pub start_pos: Point<Pixels>,
    pub start_value: f32,
}

impl LayoutSplits {
    /// Reads the current numeric value (pixels or ratio) for `target`.
    pub const fn value(&self, target: ResizeTarget) -> f32 {
        match target {
            ResizeTarget::MissionControlCol => self.mc_left_width,
            ResizeTarget::MissionControlLeftRow => self.mc_topology_ratio,
            ResizeTarget::FocusTwoPaneCol => self.focus_2p_ratio,
            ResizeTarget::FocusThreePaneCol => self.focus_3p_col_ratio,
            ResizeTarget::FocusThreePaneRightRow => self.focus_3p_row_ratio,
            ResizeTarget::FilesCol => self.files_split_ratio,
            ResizeTarget::AiQueueCol => self.ai_queue_width,
            ResizeTarget::ReplayListCol => self.replay_list_width,
            ResizeTarget::FleetBatchCol => self.fleet_batch_width,
            ResizeTarget::AiAssistantCol => self.ai_panel_width,
        }
    }

    /// Resets `target` back to its Penpot default proportion.
    pub fn reset(&mut self, target: ResizeTarget) {
        let defaults = Self::default();
        match target {
            ResizeTarget::MissionControlCol => self.mc_left_width = defaults.mc_left_width,
            ResizeTarget::MissionControlLeftRow => {
                self.mc_topology_ratio = defaults.mc_topology_ratio
            }
            ResizeTarget::FocusTwoPaneCol => self.focus_2p_ratio = defaults.focus_2p_ratio,
            ResizeTarget::FocusThreePaneCol => {
                self.focus_3p_col_ratio = defaults.focus_3p_col_ratio
            }
            ResizeTarget::FocusThreePaneRightRow => {
                self.focus_3p_row_ratio = defaults.focus_3p_row_ratio
            }
            ResizeTarget::FilesCol => self.files_split_ratio = defaults.files_split_ratio,
            ResizeTarget::AiQueueCol => self.ai_queue_width = defaults.ai_queue_width,
            ResizeTarget::ReplayListCol => self.replay_list_width = defaults.replay_list_width,
            ResizeTarget::FleetBatchCol => self.fleet_batch_width = defaults.fleet_batch_width,
            ResizeTarget::AiAssistantCol => self.ai_panel_width = defaults.ai_panel_width,
        }
    }

    /// Applies an active pointer drag delta, clamping to safe minimum/maximum panel sizes.
    pub fn apply_drag(
        &mut self,
        drag: ActiveResize,
        current_pos: Point<Pixels>,
        viewport: Size<Pixels>,
    ) {
        let dx = (current_pos.x - drag.start_pos.x).as_f32();
        let dy = (current_pos.y - drag.start_pos.y).as_f32();
        let vw = viewport.width.as_f32().max(640.0);
        let vh = viewport.height.as_f32().max(480.0);

        match drag.target {
            ResizeTarget::MissionControlCol => {
                let max_w = (vw - 380.0).clamp(320.0, 760.0);
                self.mc_left_width = (drag.start_value + dx).clamp(280.0, max_w);
            }
            ResizeTarget::MissionControlLeftRow => {
                let stage_h = (vh - 118.0).max(260.0);
                self.mc_topology_ratio = (drag.start_value + dy / stage_h).clamp(0.26, 0.78);
            }
            ResizeTarget::FocusTwoPaneCol => {
                let stage_w = (vw - 52.0).max(320.0);
                self.focus_2p_ratio = (drag.start_value + dx / stage_w).clamp(0.20, 0.80);
            }
            ResizeTarget::FocusThreePaneCol => {
                let stage_w = (vw - 52.0).max(320.0);
                self.focus_3p_col_ratio = (drag.start_value + dx / stage_w).clamp(0.22, 0.78);
            }
            ResizeTarget::FocusThreePaneRightRow => {
                let stage_h = (vh - 156.0).max(240.0);
                self.focus_3p_row_ratio = (drag.start_value + dy / stage_h).clamp(0.20, 0.80);
            }
            ResizeTarget::FilesCol => {
                let stage_w = (vw - 44.0).max(320.0);
                self.files_split_ratio = (drag.start_value + dx / stage_w).clamp(0.22, 0.78);
            }
            ResizeTarget::AiQueueCol => {
                let max_w = (vw - 380.0).clamp(260.0, 560.0);
                self.ai_queue_width = (drag.start_value + dx).clamp(220.0, max_w);
            }
            ResizeTarget::ReplayListCol => {
                let max_w = (vw - 380.0).clamp(260.0, 540.0);
                self.replay_list_width = (drag.start_value + dx).clamp(210.0, max_w);
            }
            ResizeTarget::FleetBatchCol => {
                // Batch panel is docked on the right edge, so dragging left widens it.
                let max_w = (vw - 420.0).clamp(260.0, 560.0);
                self.fleet_batch_width = (drag.start_value - dx).clamp(230.0, max_w);
            }
            ResizeTarget::AiAssistantCol => {
                // AI Assistant panel is docked on the right edge, so dragging left widens it.
                let max_w = (vw - 340.0).clamp(380.0, 860.0);
                self.ai_panel_width = (drag.start_value - dx).clamp(290.0, max_w);
            }
        }
    }
}

/// Renders a quiet-luxury vertical splitter handle between left/right panels.
pub fn col_resize_handle(
    id: &'static str,
    target: ResizeTarget,
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let is_active = ws.active_resize.is_some_and(|r| r.target == target);
    let grip_idle = tokens.tint(tokens.text_muted, 0.24);
    let grip_active = tokens.accent_sage;
    let rail_hover = tokens.tint(tokens.accent_sage, 0.22);

    div()
        .id(id)
        .w(px(14.0))
        .h_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .cursor_col_resize()
        .hover(move |s| s.bg(rail_hover).rounded(px(4.0)))
        .when(is_active, |el| el.bg(rail_hover).rounded(px(4.0)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                if ev.click_count >= 2 {
                    this.splits.reset(target);
                    this.active_resize = None;
                } else {
                    this.active_resize = Some(ActiveResize {
                        target,
                        start_pos: ev.position,
                        start_value: this.splits.value(target),
                    });
                }
                cx.stop_propagation();
                cx.notify();
            }),
        )
        .child(
            div()
                .w(px(if is_active { 3.0 } else { 2.0 }))
                .h(px(if is_active { 44.0 } else { 28.0 }))
                .rounded_full()
                .bg(if is_active { grip_active } else { grip_idle }),
        )
        .into_any_element()
}

/// Renders a quiet-luxury horizontal splitter handle between top/bottom stacked panels.
pub fn row_resize_handle(
    id: &'static str,
    target: ResizeTarget,
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let is_active = ws.active_resize.is_some_and(|r| r.target == target);
    let grip_idle = tokens.tint(tokens.text_muted, 0.24);
    let grip_active = tokens.accent_sage;
    let rail_hover = tokens.tint(tokens.accent_sage, 0.22);

    div()
        .id(id)
        .h(px(12.0))
        .w_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .cursor_row_resize()
        .hover(move |s| s.bg(rail_hover).rounded(px(4.0)))
        .when(is_active, |el| el.bg(rail_hover).rounded(px(4.0)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                if ev.click_count >= 2 {
                    this.splits.reset(target);
                    this.active_resize = None;
                } else {
                    this.active_resize = Some(ActiveResize {
                        target,
                        start_pos: ev.position,
                        start_value: this.splits.value(target),
                    });
                }
                cx.stop_propagation();
                cx.notify();
            }),
        )
        .child(
            div()
                .h(px(if is_active { 3.0 } else { 2.0 }))
                .w(px(if is_active { 44.0 } else { 28.0 }))
                .rounded_full()
                .bg(if is_active { grip_active } else { grip_idle }),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui::{point, size};

    use super::*;

    #[test]
    fn drag_clamps_and_resets_cleanly() {
        let mut splits = LayoutSplits::default();
        let viewport = size(px(1440.0), px(900.0));

        // Drag Mission Control left column wider and check bounds clamp.
        let drag = ActiveResize {
            target: ResizeTarget::MissionControlCol,
            start_pos: point(px(450.0), px(300.0)),
            start_value: splits.mc_left_width,
        };
        splits.apply_drag(drag, point(px(1200.0), px(300.0)), viewport);
        assert!(splits.mc_left_width <= 760.0);
        assert!(splits.mc_left_width >= 280.0);

        // Drag Mission Control left column narrower below min.
        splits.apply_drag(drag, point(px(-200.0), px(300.0)), viewport);
        assert_eq!(splits.mc_left_width, 280.0);

        // Reset restores Penpot default.
        splits.reset(ResizeTarget::MissionControlCol);
        assert_eq!(splits.mc_left_width, LayoutSplits::default().mc_left_width);

        // Fleet batch panel is right-docked: dragging left (negative dx) widens it.
        let batch_drag = ActiveResize {
            target: ResizeTarget::FleetBatchCol,
            start_pos: point(px(1100.0), px(300.0)),
            start_value: splits.fleet_batch_width,
        };
        splits.apply_drag(batch_drag, point(px(1000.0), px(300.0)), viewport);
        assert!((splits.fleet_batch_width - 410.0).abs() < 1e-3);
    }
}
