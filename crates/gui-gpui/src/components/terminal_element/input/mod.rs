//! Mouse selection (grid-anchored click, shift-extend, drag with auto-scroll, word/line),
//! terminal mouse reporting (SGR/X10), hyperlink hover & Ctrl/Cmd-click, context menu &
//! right/middle-click actions, zoom on Ctrl/Cmd-scroll, and scrollbar track scrubbing.

mod mouse;
mod selection;

use std::cell::Cell;

use bssh_gui_core::terminal::SessionManager;
use gpui::{Bounds, DispatchPhase, MouseButton, Pixels, Point, ScrollDelta, ScrollEvent, Window};
use uuid::Uuid;

use super::{TerminalElement, TerminalHost, TerminalPrepaintState};
use crate::components::terminal_protocol::{MouseReportKind, encode_mouse_event};

thread_local! {
    /// Active scrollbar drag owner session ID (UI-thread only).
    pub(super) static SCROLLBAR_DRAG: Cell<Option<Uuid>> = const { Cell::new(None) };
    /// Active PTY mouse-mode drag `(session_id, button)` to prevent cross-pane leakage.
    pub(super) static MOUSE_MODE_DRAG: Cell<Option<(Uuid, MouseButton)>> = const { Cell::new(None) };
}

/// Shared viewport metrics passed to each terminal mouse/scroll event handler.
#[derive(Clone, Copy)]
pub(super) struct InputMetrics {
    pub session_id: Uuid,
    pub bounds: Bounds<Pixels>,
    pub content_origin: Point<Pixels>,
    pub cell_width: Pixels,
    pub line_height: Pixels,
    pub cols: usize,
    pub rows: usize,
    pub allow_splits: bool,
    pub history_size: usize,
}

pub(super) fn register_input_handlers(
    el: &TerminalElement,
    bounds: Bounds<Pixels>,
    prepaint: &TerminalPrepaintState,
    window: &mut Window,
) {
    let metrics = InputMetrics {
        session_id: el.session_id,
        bounds,
        content_origin: prepaint.content_origin,
        cell_width: prepaint.cell_width,
        line_height: prepaint.line_height,
        cols: prepaint.cols,
        rows: prepaint.rows,
        allow_splits: el.options.allow_splits,
        history_size: prepaint.snapshot.as_deref().map_or(0, |s| s.history_size),
    };

    mouse::register_mouse_down(metrics, el, prepaint, window);
    selection::register_mouse_move(metrics, el, prepaint, window);
    selection::register_mouse_up(metrics, el, prepaint, window);
    register_scroll(metrics, el, prepaint, window);
}

fn register_scroll(
    metrics: InputMetrics,
    el: &TerminalElement,
    prepaint: &TerminalPrepaintState,
    window: &mut Window,
) {
    let scroll_hitbox = prepaint.hitbox.clone();
    let scroll_sessions = el.sessions.clone();
    let scroll_host = el.host.clone();
    window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble
            || !metrics.bounds.contains(&ev.position)
            || !scroll_hitbox.should_handle_scroll(window)
        {
            return;
        }

        let delta_lines = scroll_delta_to_lines(ev.delta, metrics.line_height);
        if delta_lines == 0 {
            return;
        }

        if ev.modifiers.control || ev.modifiers.platform {
            let delta_px = if delta_lines > 0 { 1.0 } else { -1.0 };
            match &scroll_host {
                TerminalHost::Main(ws_entity) => {
                    ws_entity.update(cx, |ws, cx| {
                        ws.adjust_session_zoom(metrics.session_id, delta_px);
                        cx.notify();
                    });
                }
                TerminalHost::Detached(det_entity) => {
                    det_entity.update(cx, |det, cx| {
                        det.adjust_zoom_delta(delta_px, cx);
                        cx.notify();
                    });
                }
            }
            return;
        }

        let modes = scroll_sessions.mode_flags(metrics.session_id);
        if modes.mouse_mode && !ev.modifiers.shift {
            let kind = if delta_lines > 0 {
                MouseReportKind::WheelUp
            } else {
                MouseReportKind::WheelDown
            };
            let cell = point_to_cell(ev.position, &metrics);
            if let Some(bytes) = encode_mouse_event(
                MouseButton::Left,
                kind,
                cell.0,
                cell.1,
                ev.modifiers,
                modes.sgr_mouse,
            ) {
                let repeats = delta_lines.unsigned_abs().clamp(1, 3);
                for _ in 0..repeats {
                    let _ = scroll_sessions.write_input(metrics.session_id, &bytes);
                }
            }
            return;
        }

        scroll_sessions.scroll_display(metrics.session_id, delta_lines);
        notify_host(&scroll_host, cx);
    });
}

pub(super) fn notify_host(host: &TerminalHost, cx: &mut gpui::App) {
    match host {
        TerminalHost::Main(ws_entity) => {
            ws_entity.update(cx, |_ws, cx| cx.notify());
        }
        TerminalHost::Detached(det_entity) => {
            det_entity.update(cx, |_det, cx| cx.notify());
        }
    }
}

pub(super) fn point_to_cell(pos: Point<Pixels>, metrics: &InputMetrics) -> (usize, usize) {
    let cw = metrics.cell_width.as_f32().max(1.0);
    let lh = metrics.line_height.as_f32().max(1.0);
    let rel_x = (pos.x - metrics.content_origin.x).as_f32();
    let rel_y = (pos.y - metrics.content_origin.y).as_f32();

    let max_col = metrics.cols.saturating_sub(1);
    let max_row = metrics.rows.saturating_sub(1);

    let col = if rel_x <= 0.0 {
        0
    } else {
        ((rel_x / cw).floor() as usize).min(max_col)
    };
    let row = if rel_y <= 0.0 {
        0
    } else {
        ((rel_y / lh).floor() as usize).min(max_row)
    };
    (col, row)
}

fn scroll_delta_to_lines(delta: ScrollDelta, line_height: Pixels) -> i32 {
    match delta {
        ScrollDelta::Lines(pt) => {
            let y = pt.y;
            if y.abs() < f32::EPSILON {
                0
            } else if y > 0.0 {
                (y * 3.0).round().max(1.0) as i32
            } else {
                (y * 3.0).round().min(-1.0) as i32
            }
        }
        ScrollDelta::Pixels(pt) => {
            let px_y = pt.y.as_f32();
            let lh = line_height.as_f32().max(1.0);
            let lines = (px_y / lh).round() as i32;
            if lines == 0 && px_y.abs() >= 4.0 {
                if px_y > 0.0 { 1 } else { -1 }
            } else {
                lines
            }
        }
    }
}

pub(super) fn grid_point_for_cell(
    sessions: &SessionManager,
    session_id: Uuid,
    cell: (usize, usize),
    snapshot: Option<&bssh_gui_core::terminal::TerminalGridSnapshot>,
) -> bssh_gui_core::terminal::GridPoint {
    sessions
        .viewport_to_grid_point(session_id, cell.0, cell.1)
        .unwrap_or_else(|| {
            let offset = snapshot.map_or(0, |s| s.display_offset as i32);
            bssh_gui_core::terminal::GridPoint {
                line: cell.1 as i32 - offset,
                col: cell.0,
            }
        })
}
