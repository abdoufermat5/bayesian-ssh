//! Hardware-accelerated GPU terminal element implementing `gpui::Element`.
//!
//! Renders cell backgrounds, selection highlights, cursor geometry, and pre-shaped
//! monospace glyph runs directly into GPUI's scene graph with live PTY auto-resize,
//! smooth scrollback wheel support, and exact cell-coordinate mouse selection.

mod input;
mod layout;
mod paint;

use std::panic;
use std::sync::Arc;

use bssh_gui_core::terminal::{SessionManager, TerminalGridSnapshot};
use bssh_gui_core::theme::ThemePalette;
use gpui::{
    App, Bounds, Element, ElementId, Entity, GlobalElementId, Hitbox, InspectorElementId, LayoutId,
    Pixels, Point, Style, Window, px, relative, size,
};
use uuid::Uuid;

use self::input::register_input_handlers;
use self::layout::{BgQuadList, ShapedLineList, prepaint_terminal};
use self::paint::paint_terminal;
use crate::app::BsshWorkspace;
use crate::theme_bridge::PaletteTokens;
use crate::views::detached_terminal::DetachedTerminalWindow;

/// Owner view hosting a `TerminalElement` (either main workspace or a detached popout window).
#[derive(Clone)]
pub enum TerminalHost {
    Main(Entity<BsshWorkspace>),
    Detached(Entity<DetachedTerminalWindow>),
}

impl From<Entity<BsshWorkspace>> for TerminalHost {
    fn from(entity: Entity<BsshWorkspace>) -> Self {
        Self::Main(entity)
    }
}

impl From<Entity<DetachedTerminalWindow>> for TerminalHost {
    fn from(entity: Entity<DetachedTerminalWindow>) -> Self {
        Self::Detached(entity)
    }
}

/// Inner horizontal padding inside the GPU terminal canvas (pixels).
pub(super) const TERMINAL_PAD_X: f32 = 10.0;

/// Inner vertical padding inside the GPU terminal canvas (pixels).
pub(super) const TERMINAL_PAD_Y: f32 = 6.0;

/// Hardware-accelerated GPU terminal grid element.
///
/// Implements `gpui::Element` directly (and therefore `gpui::IntoElement` via GPUI's
/// blanket implementation), eliminating DOM-style per-cell `div` overhead.
pub struct TerminalElement {
    pub(super) session_id: Uuid,
    pub(super) sessions: SessionManager,
    pub(super) palette: ThemePalette,
    pub(super) tokens: PaletteTokens,
    pub(super) font_size: f32,
    pub(super) line_height_ratio: f32,
    pub(super) focused: bool,
    pub(super) selection: Option<((usize, usize), (usize, usize))>,
    pub(super) host: TerminalHost,
}

impl TerminalElement {
    /// Creates a new GPU terminal element bound to a live `SessionManager` session.
    #[expect(
        clippy::too_many_arguments,
        reason = "TerminalElement owns layout metrics, palette tokens, selection state, and host handle for direct GPU painting"
    )]
    pub fn new(
        session_id: Uuid,
        sessions: SessionManager,
        palette: ThemePalette,
        tokens: PaletteTokens,
        font_size: f32,
        line_height_ratio: f32,
        focused: bool,
        selection: Option<((usize, usize), (usize, usize))>,
        host: impl Into<TerminalHost>,
    ) -> Self {
        Self {
            session_id,
            sessions,
            palette,
            tokens,
            font_size,
            line_height_ratio,
            focused,
            selection,
            host: host.into(),
        }
    }
}

/// Pre-computed GPU scene primitives produced during `Element::prepaint` and consumed in `paint`.
pub struct TerminalPrepaintState {
    pub(super) hitbox: Hitbox,
    pub(super) content_origin: Point<Pixels>,
    pub(super) cell_width: Pixels,
    pub(super) line_height: Pixels,
    pub(super) cols: usize,
    pub(super) rows: usize,
    pub(super) bg_quads: BgQuadList,
    pub(super) selection_quads: Vec<Bounds<Pixels>>,
    pub(super) cursor_rect: Option<Bounds<Pixels>>,
    pub(super) shaped_lines: ShapedLineList,
    pub(super) snapshot: Option<Arc<TerminalGridSnapshot>>,
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = TerminalPrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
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
            size: size(relative(1.0).into(), relative(1.0).into()),
            min_size: size(px(0.0).into(), px(0.0).into()),
            flex_grow: 1.0,
            ..Default::default()
        };
        let layout_id = window.request_layout(style, [], cx);
        (layout_id, ())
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
        prepaint_terminal(self, bounds, window)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        register_input_handlers(self, bounds, prepaint, window);
        paint_terminal(self, bounds, prepaint, window, cx);
    }
}
