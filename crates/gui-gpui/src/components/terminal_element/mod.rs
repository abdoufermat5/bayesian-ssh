//! Hardware-accelerated GPU terminal element implementing `gpui::Element`.
//!
//! Renders cell backgrounds, search highlights, grid-anchored selection highlights,
//! configurable blinking cursor geometry, visual bell flashes, thin scrollbars, and
//! pre-shaped monospace glyph runs directly into GPUI's scene graph with live PTY
//! auto-resize, smooth scrollback wheel support, mouse reporting, and hyperlinks.

mod input;
mod layout;
mod paint;

use std::panic;
use std::sync::Arc;

use bssh_gui_core::settings_store::CursorStyleSetting;
use bssh_gui_core::terminal::{
    GridPoint, SessionManager, TerminalGridSnapshot, TerminalSearchMatch,
};
use bssh_gui_core::theme::ThemePalette;
use gpui::{
    App, Bounds, Element, ElementId, Entity, GlobalElementId, Hitbox, InspectorElementId, LayoutId,
    Pixels, Point, Style, Window, px, relative, size,
};
use uuid::Uuid;

use self::input::register_input_handlers;
pub use self::layout::evict_terminal_row_cache;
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

/// Visual, behavioral, and overlay rendering options passed to [`TerminalElement`].
#[derive(Debug, Clone)]
pub struct TerminalRenderOptions {
    pub font_family: String,
    pub font_size: f32,
    pub line_height_ratio: f32,
    pub cursor_style: CursorStyleSetting,
    pub cursor_blink: bool,
    pub focused: bool,
    pub allow_splits: bool,
    pub visual_bell_active: bool,
    pub selection: Option<(GridPoint, GridPoint)>,
    pub search_matches: Vec<TerminalSearchMatch>,
    pub active_search_match: Option<usize>,
    pub hovered_link: Option<String>,
}

/// Resolved cursor shape after combining DECSCUSR sequence and user preferences.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RenderedCursorShape {
    Block,
    Beam,
    Underline,
    HollowBlock,
}

/// Pre-computed cursor geometry and shape for the current frame.
#[derive(Debug, Clone, Copy)]
pub(super) struct CursorDraw {
    pub(super) rect: Bounds<Pixels>,
    pub(super) shape: RenderedCursorShape,
}

/// Inner horizontal padding inside the GPU terminal canvas (pixels).
pub(super) const TERMINAL_PAD_X: f32 = 10.0;

/// Inner vertical padding inside the GPU terminal canvas (pixels).
pub(super) const TERMINAL_PAD_Y: f32 = 6.0;

/// Width of the clickable scrollbar track along the right edge (pixels).
pub(super) const SCROLLBAR_TRACK_WIDTH: f32 = 10.0;

/// Width of the visible rounded scrollbar thumb (pixels).
pub(super) const SCROLLBAR_THUMB_WIDTH: f32 = 4.0;

/// Distance from the right edge of the terminal bounds to the scrollbar thumb's left edge (pixels).
pub(super) const SCROLLBAR_RIGHT_INSET: f32 = 6.0;

/// Hardware-accelerated GPU terminal grid element.
///
/// Implements `gpui::Element` directly (and therefore `gpui::IntoElement` via GPUI's
/// blanket implementation), eliminating DOM-style per-cell `div` overhead.
pub struct TerminalElement {
    pub(super) session_id: Uuid,
    pub(super) sessions: SessionManager,
    pub(super) palette: ThemePalette,
    pub(super) tokens: PaletteTokens,
    pub(super) options: TerminalRenderOptions,
    pub(super) host: TerminalHost,
}

impl TerminalElement {
    /// Creates a new GPU terminal element bound to a live `SessionManager` session.
    pub fn new(
        session_id: Uuid,
        sessions: SessionManager,
        palette: ThemePalette,
        tokens: PaletteTokens,
        options: TerminalRenderOptions,
        host: impl Into<TerminalHost>,
    ) -> Self {
        Self {
            session_id,
            sessions,
            palette,
            tokens,
            options,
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
    pub(super) search_quads: Vec<(Bounds<Pixels>, bool)>,
    pub(super) selection_quads: Vec<Bounds<Pixels>>,
    pub(super) cursor_draw: Option<CursorDraw>,
    pub(super) scrollbar_thumb: Option<Bounds<Pixels>>,
    pub(super) hyperlink_hovered: bool,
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
