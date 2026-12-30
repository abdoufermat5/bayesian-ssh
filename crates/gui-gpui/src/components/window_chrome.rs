//! Custom Penpot Client-Side Window Decorations (Wayland / X11 / macOS).
//!
//! Replaces default OS/Wayland titlebars with:
//! - Quiet-luxury circular window controls integrated into `Island-Telemetry` (Penpot `02.A`)
//!   and the Detached Popout Window header pill (Penpot `02.C`)
//! - Native window drag & double-click-to-maximize support
//! - Invisible 5px edge and 10px corner hit strips for effortless client-side window resizing.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, CursorStyle, Global, MouseButton, MouseDownEvent, Pixels, ResizeEdge,
    Size, Window, WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowDecorations,
    WindowOptions, div, prelude::*, px,
};

use crate::components::tooltip::text_tooltip;
use crate::theme_bridge::PaletteTokens;

/// Application-level close interceptor invoked by the custom titlebar close (`×`) button.
///
/// Returning `true` allows the window to be removed immediately via `window.remove_window()`.
/// Returning `false` cancels direct removal (when the callback already handled the close).
/// Handlers should inspect the target `Window` (e.g. its `window_id()`) so detached popout
/// windows close directly without affecting the main window or system tray.
type CloseHandlerFn = Rc<dyn Fn(&mut Window, &mut App) -> bool>;

pub struct MainWindowCloseHandler {
    handler: CloseHandlerFn,
}

impl Global for MainWindowCloseHandler {}

impl MainWindowCloseHandler {
    /// Creates a new custom-titlebar close interceptor.
    pub fn new(handler: impl Fn(&mut Window, &mut App) -> bool + 'static) -> Self {
        Self {
            handler: Rc::new(handler),
        }
    }
}

/// Builds consistent client-side decorated `WindowOptions` (no ugly default Wayland header).
pub fn client_window_options(
    bounds: Bounds<Pixels>,
    min_size: Size<Pixels>,
    app_id: &str,
) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(min_size),
        titlebar: None,
        window_decorations: Some(WindowDecorations::Client),
        window_background: WindowBackgroundAppearance::Opaque,
        app_id: Some(app_id.to_string()),
        ..Default::default()
    }
}

/// Renders the 3 quiet-luxury circular window controls (Minimize, Maximize/Restore, Close)
/// matching Penpot `02.A` (`Island-Telemetry`) and `02.C` (`Detached GPU Popout`).
pub fn render_window_controls(id_prefix: &'static str, tokens: &PaletteTokens) -> AnyElement {
    let min_idle = tokens.tint(tokens.text_muted, 0.48);
    let min_hover = tokens.accent_steel;
    let max_idle = tokens.tint(tokens.text_muted, 0.62);
    let max_hover = tokens.accent_sage;
    let close_idle = tokens.tint(tokens.status_err, 0.72);
    let close_hover = tokens.status_err;

    let hover_wash = tokens.hover_wash();

    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .pl(px(2.0))
        .flex_shrink_0()
        .child(
            div()
                .id((id_prefix, 1usize))
                .window_control_area(WindowControlArea::Min)
                .flex()
                .items_center()
                .justify_center()
                .w(px(20.0))
                .h(px(20.0))
                .rounded_full()
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .tooltip(text_tooltip("Minimize window", tokens))
                .on_mouse_down(MouseButton::Left, |_ev, _window, cx| {
                    cx.stop_propagation();
                })
                .on_click(|_ev, window, _cx| {
                    window.minimize_window();
                })
                .child(
                    div()
                        .w(px(11.0))
                        .h(px(11.0))
                        .rounded_full()
                        .bg(min_idle)
                        .hover(move |s| s.bg(min_hover)),
                ),
        )
        .child(
            div()
                .id((id_prefix, 2usize))
                .window_control_area(WindowControlArea::Max)
                .flex()
                .items_center()
                .justify_center()
                .w(px(20.0))
                .h(px(20.0))
                .rounded_full()
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .tooltip(text_tooltip("Maximize / restore window", tokens))
                .on_mouse_down(MouseButton::Left, |_ev, _window, cx| {
                    cx.stop_propagation();
                })
                .on_click(|_ev, window, _cx| {
                    window.zoom_window();
                })
                .child(
                    div()
                        .w(px(11.0))
                        .h(px(11.0))
                        .rounded_full()
                        .bg(max_idle)
                        .hover(move |s| s.bg(max_hover)),
                ),
        )
        .child(
            div()
                .id((id_prefix, 3usize))
                .window_control_area(WindowControlArea::Close)
                .flex()
                .items_center()
                .justify_center()
                .w(px(20.0))
                .h(px(20.0))
                .rounded_full()
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .tooltip(text_tooltip("Close window", tokens))
                .on_mouse_down(MouseButton::Left, |_ev, _window, cx| {
                    cx.stop_propagation();
                })
                .on_click(|_ev, window, cx| {
                    let handler = cx
                        .try_global::<MainWindowCloseHandler>()
                        .map(|h| Rc::clone(&h.handler));
                    let should_close = match handler {
                        Some(f) => f(window, cx),
                        None => true,
                    };
                    if should_close {
                        window.remove_window();
                    }
                })
                .child(
                    div()
                        .w(px(11.0))
                        .h(px(11.0))
                        .rounded_full()
                        .bg(close_idle)
                        .hover(move |s| s.bg(close_hover)),
                ),
        )
        .into_any_element()
}

/// Renders invisible Wayland/X11 client-side window resize strips along all 4 edges & 4 corners.
pub fn render_window_resize_edges(id_prefix: &'static str) -> Vec<AnyElement> {
    const EDGE_PX: f32 = 5.0;
    const CORNER_PX: f32 = 10.0;

    fn make_edge(
        id_prefix: &'static str,
        idx: usize,
        edge: ResizeEdge,
        cursor: CursorStyle,
        configure: impl FnOnce(gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div>,
    ) -> AnyElement {
        configure(div().id((id_prefix, idx)))
            .absolute()
            .cursor(cursor)
            .on_mouse_down(
                MouseButton::Left,
                move |_ev: &MouseDownEvent, window, cx| {
                    window.start_window_resize(edge);
                    cx.stop_propagation();
                },
            )
            .into_any_element()
    }

    vec![
        // Edges (inset past corners so diagonal corner grips win cleanly)
        make_edge(
            id_prefix,
            10,
            ResizeEdge::Top,
            CursorStyle::ResizeUpDown,
            |d| {
                d.top_0()
                    .left(px(CORNER_PX))
                    .right(px(CORNER_PX))
                    .h(px(EDGE_PX))
            },
        ),
        make_edge(
            id_prefix,
            11,
            ResizeEdge::Bottom,
            CursorStyle::ResizeUpDown,
            |d| {
                d.bottom_0()
                    .left(px(CORNER_PX))
                    .right(px(CORNER_PX))
                    .h(px(EDGE_PX))
            },
        ),
        make_edge(
            id_prefix,
            12,
            ResizeEdge::Left,
            CursorStyle::ResizeLeftRight,
            |d| {
                d.left_0()
                    .top(px(CORNER_PX))
                    .bottom(px(CORNER_PX))
                    .w(px(EDGE_PX))
            },
        ),
        make_edge(
            id_prefix,
            13,
            ResizeEdge::Right,
            CursorStyle::ResizeLeftRight,
            |d| {
                d.right_0()
                    .top(px(CORNER_PX))
                    .bottom(px(CORNER_PX))
                    .w(px(EDGE_PX))
            },
        ),
        // Corners
        make_edge(
            id_prefix,
            14,
            ResizeEdge::TopLeft,
            CursorStyle::ResizeUpLeftDownRight,
            |d| d.top_0().left_0().w(px(CORNER_PX)).h(px(CORNER_PX)),
        ),
        make_edge(
            id_prefix,
            15,
            ResizeEdge::TopRight,
            CursorStyle::ResizeUpRightDownLeft,
            |d| d.top_0().right_0().w(px(CORNER_PX)).h(px(CORNER_PX)),
        ),
        make_edge(
            id_prefix,
            16,
            ResizeEdge::BottomLeft,
            CursorStyle::ResizeUpRightDownLeft,
            |d| d.bottom_0().left_0().w(px(CORNER_PX)).h(px(CORNER_PX)),
        ),
        make_edge(
            id_prefix,
            17,
            ResizeEdge::BottomRight,
            CursorStyle::ResizeUpLeftDownRight,
            |d| d.bottom_0().right_0().w(px(CORNER_PX)).h(px(CORNER_PX)),
        ),
    ]
}
