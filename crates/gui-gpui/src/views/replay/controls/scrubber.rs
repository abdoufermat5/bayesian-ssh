//! GPU-painted clickable/draggable replay scrubber track element.

use std::panic;

use gpui::{
    App, BorderStyle, Bounds, Corners, CursorStyle, DispatchPhase, Edges, Element, ElementId,
    Entity, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, Pixels, Style, Window, point, px, quad, relative, size,
};

use super::seek_workspace;
use crate::app::BsshWorkspace;
use crate::theme_bridge::PaletteTokens;

const TRACK_HEIGHT_PX: f32 = 22.0;
const RAIL_HEIGHT_PX: f32 = 6.0;
const THUMB_RADIUS_PX: f32 = 6.0;
const TICK_WIDTH_PX: f32 = 2.0;
const TICK_HEIGHT_PX: f32 = 10.0;

/// Continuous GPU-painted clickable/draggable progress track with pill rail,
/// filled accent progress, command tick markers, and circular playhead thumb.
pub(super) struct ReplayScrubTrack {
    pub(super) workspace: Entity<BsshWorkspace>,
    pub(super) selected_idx: usize,
    pub(super) progress: f32,
    pub(super) marker_positions: Vec<f32>,
    pub(super) tokens: PaletteTokens,
}

impl Element for ReplayScrubTrack {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name("replay-scrub-track".into()))
    }

    fn source_location(&self) -> Option<&'static panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            size: size(relative(1.0).into(), px(TRACK_HEIGHT_PX).into()),
            flex_shrink: 0.0,
            ..Default::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        window.set_cursor_style(CursorStyle::PointingHand, hitbox);

        let track_left = bounds.origin.x.as_f32() + THUMB_RADIUS_PX;
        let track_w = (bounds.size.width.as_f32() - THUMB_RADIUS_PX * 2.0).max(1.0);
        let center_y = bounds.origin.y.as_f32() + bounds.size.height.as_f32() * 0.5;
        let rail_top = center_y - RAIL_HEIGHT_PX * 0.5;
        let rail_radius = RAIL_HEIGHT_PX * 0.5;

        // 1. Click-to-seek anywhere along the continuous track.
        let down_hitbox = hitbox.clone();
        let down_ws = self.workspace.clone();
        let down_idx = self.selected_idx;
        window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble
                || ev.button != MouseButton::Left
                || !bounds.contains(&ev.position)
                || !down_hitbox.is_hovered_at(ev.position, window)
            {
                return;
            }
            let frac = ((ev.position.x.as_f32() - track_left) / track_w).clamp(0.0, 1.0);
            down_ws.update(cx, |ws, cx| {
                seek_workspace(ws, down_idx, frac);
                cx.notify();
            });
        });

        // 2. Smooth drag-to-scrub while left button is held inside the track.
        let drag_hitbox = hitbox.clone();
        let drag_ws = self.workspace.clone();
        let drag_idx = self.selected_idx;
        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble
                || ev.pressed_button != Some(MouseButton::Left)
                || !bounds.contains(&ev.position)
                || !drag_hitbox.is_hovered_at(ev.position, window)
            {
                return;
            }
            let frac = ((ev.position.x.as_f32() - track_left) / track_w).clamp(0.0, 1.0);
            drag_ws.update(cx, |ws, cx| {
                seek_workspace(ws, drag_idx, frac);
                cx.notify();
            });
        });

        // 3. Paint rounded pill rail background.
        let rail_bounds = Bounds {
            origin: point(px(track_left), px(rail_top)),
            size: size(px(track_w), px(RAIL_HEIGHT_PX)),
        };
        window.paint_quad(quad(
            rail_bounds,
            Corners::all(px(rail_radius)),
            self.tokens.tint(self.tokens.text_primary, 0.11),
            Edges::all(px(1.0)),
            self.tokens.tint(self.tokens.border_subtle, 0.65),
            BorderStyle::Solid,
        ));

        // 4. Paint filled accent progress bar.
        let fill_w = (track_w * self.progress).clamp(0.0, track_w);
        if fill_w > 0.5 {
            let fill_bounds = Bounds {
                origin: point(px(track_left), px(rail_top)),
                size: size(px(fill_w), px(RAIL_HEIGHT_PX)),
            };
            window.paint_quad(quad(
                fill_bounds,
                Corners::all(px(rail_radius)),
                self.tokens.accent_sage,
                Edges::all(px(0.0)),
                gpui::transparent_black(),
                BorderStyle::Solid,
            ));
        }

        // 5. Paint subtle vertical tick markers for extracted command timestamps.
        for &frac in &self.marker_positions {
            let clamped = frac.clamp(0.0, 1.0);
            let tick_x = track_left + track_w * clamped - TICK_WIDTH_PX * 0.5;
            let tick_bounds = Bounds {
                origin: point(px(tick_x), px(center_y - TICK_HEIGHT_PX * 0.5)),
                size: size(px(TICK_WIDTH_PX), px(TICK_HEIGHT_PX)),
            };
            let tick_color = if clamped <= self.progress {
                self.tokens.tint(self.tokens.cta_bg, 0.85)
            } else {
                self.tokens.tint(self.tokens.ai_amber, 0.78)
            };
            window.paint_quad(quad(
                tick_bounds,
                Corners::all(px(1.0)),
                tick_color,
                Edges::all(px(0.0)),
                gpui::transparent_black(),
                BorderStyle::Solid,
            ));
        }

        // 6. Paint subtle playhead halo + circular thumb centered at current progress.
        let playhead_x = track_left + track_w * self.progress;
        let halo_r = THUMB_RADIUS_PX + 2.5;
        let halo_bounds = Bounds {
            origin: point(px(playhead_x - halo_r), px(center_y - halo_r)),
            size: size(px(halo_r * 2.0), px(halo_r * 2.0)),
        };
        window.paint_quad(quad(
            halo_bounds,
            Corners::all(px(halo_r)),
            self.tokens.tint(self.tokens.accent_sage, 0.22),
            Edges::all(px(0.0)),
            gpui::transparent_black(),
            BorderStyle::Solid,
        ));

        let thumb_bounds = Bounds {
            origin: point(
                px(playhead_x - THUMB_RADIUS_PX),
                px(center_y - THUMB_RADIUS_PX),
            ),
            size: size(px(THUMB_RADIUS_PX * 2.0), px(THUMB_RADIUS_PX * 2.0)),
        };
        window.paint_quad(quad(
            thumb_bounds,
            Corners::all(px(THUMB_RADIUS_PX)),
            self.tokens.cta_bg,
            Edges::all(px(2.0)),
            self.tokens.accent_sage,
            BorderStyle::Solid,
        ));
    }
}
