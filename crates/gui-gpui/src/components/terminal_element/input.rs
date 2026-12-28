//! Mouse selection (grid-anchored click, shift-extend, drag with auto-scroll, word/line),
//! terminal mouse reporting (SGR/X10), hyperlink hover & Ctrl/Cmd-click, context menu &
//! right/middle-click actions, zoom on Ctrl/Cmd-scroll, and scrollbar track scrubbing.

use std::cell::Cell;

use bssh_gui_core::terminal::{GridPoint, SessionManager, TerminalGridSnapshot};
use gpui::{
    Bounds, DispatchPhase, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, ScrollDelta, ScrollEvent, Window, px,
};
use uuid::Uuid;

use super::layout::{sanitize_cell_char, scrollbar_offset_from_y};
use super::{SCROLLBAR_TRACK_WIDTH, TerminalElement, TerminalHost, TerminalPrepaintState};
use crate::components::terminal_protocol::{
    MouseReportKind, RightClickDecision, encode_mouse_event, resolve_right_click,
};

thread_local! {
    /// Active scrollbar drag owner session ID (UI-thread only).
    static SCROLLBAR_DRAG: Cell<Option<Uuid>> = const { Cell::new(None) };
    /// Active PTY mouse-mode drag `(session_id, button)` to prevent cross-pane leakage.
    static MOUSE_MODE_DRAG: Cell<Option<(Uuid, MouseButton)>> = const { Cell::new(None) };
}

pub(super) fn register_input_handlers(
    el: &TerminalElement,
    bounds: Bounds<Pixels>,
    prepaint: &TerminalPrepaintState,
    window: &mut Window,
) {
    let session_id = el.session_id;
    let content_origin = prepaint.content_origin;
    let cell_width = prepaint.cell_width;
    let line_height = prepaint.line_height;
    let cols = prepaint.cols;
    let rows = prepaint.rows;
    let allow_splits = el.options.allow_splits;
    let history_size = prepaint.snapshot.as_deref().map_or(0, |s| s.history_size);

    // MouseDown (Left, Right, Middle).
    let down_snapshot = prepaint.snapshot.clone();
    let down_hitbox = prepaint.hitbox.clone();
    let down_sessions = el.sessions.clone();
    let down_host = el.host.clone();
    window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble
            || !bounds.contains(&ev.position)
            || !down_hitbox.is_hovered_at(ev.position, window)
        {
            return;
        }

        let cell = point_to_cell(
            ev.position,
            content_origin,
            cell_width,
            line_height,
            cols,
            rows,
        );
        let modes = down_sessions.mode_flags(session_id);

        match ev.button {
            MouseButton::Left => {
                // Scrollbar track click/drag jumps directly into scrollback.
                if history_size > 0 && ev.position.x >= bounds.right() - px(SCROLLBAR_TRACK_WIDTH) {
                    let target_offset =
                        scrollbar_offset_from_y(ev.position.y, bounds, rows, history_size);
                    SCROLLBAR_DRAG.set(Some(session_id));
                    down_sessions.scroll_to_offset(session_id, target_offset);
                    match &down_host {
                        TerminalHost::Main(ws_entity) => {
                            ws_entity.update(cx, |ws, cx| {
                                ws.dismiss_terminal_context_menu();
                                ws.core.set_active_session(session_id);
                                window.focus(&ws.focus_handle, cx);
                                cx.notify();
                            });
                        }
                        TerminalHost::Detached(det_entity) => {
                            det_entity.update(cx, |det, cx| {
                                det.dismiss_context_menu();
                                window.focus(&det.focus_handle, cx);
                                cx.notify();
                            });
                        }
                    }
                    return;
                }

                // Ctrl/Cmd + Click opens hyperlinks directly.
                if (ev.modifiers.control || ev.modifiers.platform)
                    && let Some(url) = down_sessions.hyperlink_at(session_id, cell.0, cell.1)
                {
                    match &down_host {
                        TerminalHost::Main(ws_entity) => {
                            ws_entity.update(cx, |ws, cx| {
                                ws.dismiss_terminal_context_menu();
                                ws.core.set_active_session(session_id);
                                window.focus(&ws.focus_handle, cx);
                                ws.open_terminal_link(&url);
                                cx.notify();
                            });
                        }
                        TerminalHost::Detached(det_entity) => {
                            det_entity.update(cx, |det, cx| {
                                det.dismiss_context_menu();
                                window.focus(&det.focus_handle, cx);
                                det.open_link(&url, cx);
                                cx.notify();
                            });
                        }
                    }
                    return;
                }

                // Forward press to PTY when terminal mouse mode is active (Shift bypasses).
                if modes.mouse_mode && !ev.modifiers.shift {
                    MOUSE_MODE_DRAG.set(Some((session_id, MouseButton::Left)));
                    if let Some(bytes) = encode_mouse_event(
                        MouseButton::Left,
                        MouseReportKind::Press,
                        cell.0,
                        cell.1,
                        ev.modifiers,
                        modes.sgr_mouse,
                    ) {
                        let _ = down_sessions.write_input(session_id, &bytes);
                    }
                    match &down_host {
                        TerminalHost::Main(ws_entity) => {
                            ws_entity.update(cx, |ws, cx| {
                                ws.dismiss_terminal_context_menu();
                                ws.core.set_active_session(session_id);
                                window.focus(&ws.focus_handle, cx);
                                cx.notify();
                            });
                        }
                        TerminalHost::Detached(det_entity) => {
                            det_entity.update(cx, |det, cx| {
                                det.dismiss_context_menu();
                                window.focus(&det.focus_handle, cx);
                                cx.notify();
                            });
                        }
                    }
                    return;
                }

                let grid_pt =
                    grid_point_for_cell(&down_sessions, session_id, cell, down_snapshot.as_deref());
                let word_or_line = match ev.click_count {
                    2 => {
                        let (start_col, end_col) = down_snapshot
                            .as_deref()
                            .map(|snap| word_bounds_in_snapshot(snap, cell.1, cell.0, cols))
                            .unwrap_or((cell.0, cell.0));
                        Some((
                            GridPoint {
                                line: grid_pt.line,
                                col: start_col,
                            },
                            GridPoint {
                                line: grid_pt.line,
                                col: end_col,
                            },
                        ))
                    }
                    count if count >= 3 => {
                        let max_col = cols.saturating_sub(1);
                        Some((
                            GridPoint {
                                line: grid_pt.line,
                                col: 0,
                            },
                            GridPoint {
                                line: grid_pt.line,
                                col: max_col,
                            },
                        ))
                    }
                    _ => None,
                };
                let shift_extend = ev.modifiers.shift;

                match &down_host {
                    TerminalHost::Main(ws_entity) => {
                        ws_entity.update(cx, |ws, cx| {
                            ws.dismiss_terminal_context_menu();
                            ws.core.set_active_session(session_id);
                            window.focus(&ws.focus_handle, cx);
                            let copy_on_select = ws.core.settings.terminal.copy_on_select;
                            if let Some((start, end)) = word_or_line {
                                ws.selecting_terminal = None;
                                ws.term_selection = Some((session_id, start, end));
                                if copy_on_select {
                                    ws.copy_terminal_selection(session_id, cx);
                                }
                            } else if shift_extend
                                && let Some((sel_sid, anchor, _)) = ws.term_selection
                                && sel_sid == session_id
                            {
                                ws.selecting_terminal = Some((session_id, anchor));
                                ws.term_selection = Some((session_id, anchor, grid_pt));
                            } else {
                                ws.selecting_terminal = Some((session_id, grid_pt));
                                ws.term_selection = Some((session_id, grid_pt, grid_pt));
                            }
                            cx.notify();
                        });
                    }
                    TerminalHost::Detached(det_entity) => {
                        det_entity.update(cx, |det, cx| {
                            det.dismiss_context_menu();
                            window.focus(&det.focus_handle, cx);
                            let copy_on_select = det.terminal_behavior(cx).copy_on_select;
                            if let Some((start, end)) = word_or_line {
                                det.selecting_terminal = None;
                                det.term_selection = Some((session_id, start, end));
                                if copy_on_select {
                                    det.copy_selection(cx);
                                }
                            } else if shift_extend
                                && let Some((sel_sid, anchor, _)) = det.term_selection
                                && sel_sid == session_id
                            {
                                det.selecting_terminal = Some((session_id, anchor));
                                det.term_selection = Some((session_id, anchor, grid_pt));
                            } else {
                                det.selecting_terminal = Some((session_id, grid_pt));
                                det.term_selection = Some((session_id, grid_pt, grid_pt));
                            }
                            cx.notify();
                        });
                    }
                }
            }
            MouseButton::Right => {
                if modes.mouse_mode && !ev.modifiers.shift {
                    MOUSE_MODE_DRAG.set(Some((session_id, MouseButton::Right)));
                    if let Some(bytes) = encode_mouse_event(
                        MouseButton::Right,
                        MouseReportKind::Press,
                        cell.0,
                        cell.1,
                        ev.modifiers,
                        modes.sgr_mouse,
                    ) {
                        let _ = down_sessions.write_input(session_id, &bytes);
                    }
                    match &down_host {
                        TerminalHost::Main(ws_entity) => {
                            ws_entity.update(cx, |ws, cx| {
                                ws.core.set_active_session(session_id);
                                window.focus(&ws.focus_handle, cx);
                                cx.notify();
                            });
                        }
                        TerminalHost::Detached(det_entity) => {
                            det_entity.update(cx, |det, cx| {
                                window.focus(&det.focus_handle, cx);
                                cx.notify();
                            });
                        }
                    }
                    return;
                }

                match &down_host {
                    TerminalHost::Main(ws_entity) => {
                        ws_entity.update(cx, |ws, cx| {
                            ws.core.set_active_session(session_id);
                            window.focus(&ws.focus_handle, cx);
                            let has_selection = matches!(
                                ws.term_selection,
                                Some((sel_sid, _, _)) if sel_sid == session_id
                            );
                            match resolve_right_click(
                                ws.core.settings.terminal.right_click_action,
                                ev.modifiers.shift,
                                has_selection,
                            ) {
                                RightClickDecision::OpenMenu => {
                                    let link_url =
                                        down_sessions.hyperlink_at(session_id, cell.0, cell.1);
                                    ws.open_terminal_context_menu(
                                        session_id,
                                        ev.position,
                                        link_url,
                                        allow_splits,
                                    );
                                    cx.notify();
                                }
                                RightClickDecision::Paste => {
                                    ws.paste_clipboard_to_session(session_id, cx);
                                }
                                RightClickDecision::CopySelection => {
                                    ws.copy_terminal_selection(session_id, cx);
                                }
                            }
                        });
                    }
                    TerminalHost::Detached(det_entity) => {
                        det_entity.update(cx, |det, cx| {
                            window.focus(&det.focus_handle, cx);
                            let prefs = det.terminal_behavior(cx);
                            let has_selection = matches!(
                                det.term_selection,
                                Some((sel_sid, _, _)) if sel_sid == session_id
                            );
                            match resolve_right_click(
                                prefs.right_click_action,
                                ev.modifiers.shift,
                                has_selection,
                            ) {
                                RightClickDecision::OpenMenu => {
                                    let link_url =
                                        down_sessions.hyperlink_at(session_id, cell.0, cell.1);
                                    det.open_context_menu(ev.position, link_url);
                                    cx.notify();
                                }
                                RightClickDecision::Paste => {
                                    det.paste_clipboard(cx);
                                }
                                RightClickDecision::CopySelection => {
                                    det.copy_selection(cx);
                                }
                            }
                        });
                    }
                }
            }
            MouseButton::Middle => {
                if modes.mouse_mode && !ev.modifiers.shift {
                    MOUSE_MODE_DRAG.set(Some((session_id, MouseButton::Middle)));
                    if let Some(bytes) = encode_mouse_event(
                        MouseButton::Middle,
                        MouseReportKind::Press,
                        cell.0,
                        cell.1,
                        ev.modifiers,
                        modes.sgr_mouse,
                    ) {
                        let _ = down_sessions.write_input(session_id, &bytes);
                    }
                    match &down_host {
                        TerminalHost::Main(ws_entity) => {
                            ws_entity.update(cx, |ws, cx| {
                                ws.dismiss_terminal_context_menu();
                                ws.core.set_active_session(session_id);
                                window.focus(&ws.focus_handle, cx);
                                cx.notify();
                            });
                        }
                        TerminalHost::Detached(det_entity) => {
                            det_entity.update(cx, |det, cx| {
                                det.dismiss_context_menu();
                                window.focus(&det.focus_handle, cx);
                                cx.notify();
                            });
                        }
                    }
                    return;
                }

                match &down_host {
                    TerminalHost::Main(ws_entity) => {
                        ws_entity.update(cx, |ws, cx| {
                            ws.dismiss_terminal_context_menu();
                            ws.core.set_active_session(session_id);
                            window.focus(&ws.focus_handle, cx);
                            if ws.core.settings.terminal.middle_click_paste {
                                ws.paste_clipboard_to_session(session_id, cx);
                            } else {
                                cx.notify();
                            }
                        });
                    }
                    TerminalHost::Detached(det_entity) => {
                        det_entity.update(cx, |det, cx| {
                            det.dismiss_context_menu();
                            window.focus(&det.focus_handle, cx);
                            if det.terminal_behavior(cx).middle_click_paste {
                                det.paste_clipboard(cx);
                            } else {
                                cx.notify();
                            }
                        });
                    }
                }
            }
            MouseButton::Navigate(_) => {}
        }
    });

    // MouseMove: scrollbar scrub, PTY mouse drag, selection drag + auto-scroll, hyperlink hover.
    let move_snapshot = prepaint.snapshot.clone();
    let move_hitbox = prepaint.hitbox.clone();
    let move_sessions = el.sessions.clone();
    let move_host = el.host.clone();
    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble {
            return;
        }

        if ev.dragging() {
            if SCROLLBAR_DRAG.get() == Some(session_id) && history_size > 0 {
                let target_offset =
                    scrollbar_offset_from_y(ev.position.y, bounds, rows, history_size);
                move_sessions.scroll_to_offset(session_id, target_offset);
                notify_host(&move_host, cx);
                return;
            }

            let cell = point_to_cell(
                ev.position,
                content_origin,
                cell_width,
                line_height,
                cols,
                rows,
            );
            let modes = move_sessions.mode_flags(session_id);

            if let Some((drag_sid, drag_btn)) = MOUSE_MODE_DRAG.get()
                && drag_sid == session_id
            {
                if modes.mouse_mode && !ev.modifiers.shift {
                    let button = ev.pressed_button.unwrap_or(drag_btn);
                    if let Some(bytes) = encode_mouse_event(
                        button,
                        MouseReportKind::Drag,
                        cell.0,
                        cell.1,
                        ev.modifiers,
                        modes.sgr_mouse,
                    ) {
                        let _ = move_sessions.write_input(session_id, &bytes);
                    }
                }
                return;
            }

            // Auto-scroll 1 line when drag-selecting past the top or bottom edge.
            let is_selecting_here = match &move_host {
                TerminalHost::Main(ws_entity) => matches!(
                    ws_entity.read(cx).selecting_terminal,
                    Some((sel_sid, _)) if sel_sid == session_id
                ),
                TerminalHost::Detached(det_entity) => matches!(
                    det_entity.read(cx).selecting_terminal,
                    Some((sel_sid, _)) if sel_sid == session_id
                ),
            };
            if !is_selecting_here {
                return;
            }

            if ev.position.y < bounds.top() {
                move_sessions.scroll_display(session_id, 1);
            } else if ev.position.y > bounds.bottom() {
                move_sessions.scroll_display(session_id, -1);
            }

            let grid_pt =
                grid_point_for_cell(&move_sessions, session_id, cell, move_snapshot.as_deref());
            match &move_host {
                TerminalHost::Main(ws_entity) => {
                    ws_entity.update(cx, |ws, cx| {
                        if let Some((sel_sid, anchor)) = ws.selecting_terminal
                            && sel_sid == session_id
                        {
                            let next = Some((session_id, anchor, grid_pt));
                            if ws.term_selection != next {
                                ws.term_selection = next;
                                cx.notify();
                            }
                        }
                    });
                }
                TerminalHost::Detached(det_entity) => {
                    det_entity.update(cx, |det, cx| {
                        if let Some((sel_sid, anchor)) = det.selecting_terminal
                            && sel_sid == session_id
                        {
                            let next = Some((session_id, anchor, grid_pt));
                            if det.term_selection != next {
                                det.term_selection = next;
                                cx.notify();
                            }
                        }
                    });
                }
            }
            return;
        }

        // Not dragging: track Ctrl/Cmd-hovered hyperlink URL.
        let desired_link = if (ev.modifiers.control || ev.modifiers.platform)
            && bounds.contains(&ev.position)
            && move_hitbox.is_hovered_at(ev.position, window)
        {
            let cell = point_to_cell(
                ev.position,
                content_origin,
                cell_width,
                line_height,
                cols,
                rows,
            );
            move_sessions.hyperlink_at(session_id, cell.0, cell.1)
        } else {
            None
        };

        match &move_host {
            TerminalHost::Main(ws_entity) => {
                ws_entity.update(cx, |ws, cx| {
                    if let Some(url) = desired_link {
                        let next = Some((session_id, url));
                        if ws.hovered_link != next {
                            ws.hovered_link = next;
                            cx.notify();
                        }
                    } else if matches!(ws.hovered_link, Some((sid, _)) if sid == session_id) {
                        ws.hovered_link = None;
                        cx.notify();
                    }
                });
            }
            TerminalHost::Detached(det_entity) => {
                det_entity.update(cx, |det, cx| {
                    if det.hovered_link != desired_link {
                        det.hovered_link = desired_link;
                        cx.notify();
                    }
                });
            }
        }
    });

    // MouseUp: end scrollbar drag, forward PTY release, or finalize selection (and copy_on_select).
    let up_snapshot = prepaint.snapshot.clone();
    let up_sessions = el.sessions.clone();
    let up_host = el.host.clone();
    window.on_mouse_event(move |ev: &MouseUpEvent, phase, _window, cx| {
        if phase != DispatchPhase::Bubble {
            return;
        }

        if ev.button == MouseButton::Left && SCROLLBAR_DRAG.get() == Some(session_id) {
            SCROLLBAR_DRAG.set(None);
            return;
        }

        let cell = point_to_cell(
            ev.position,
            content_origin,
            cell_width,
            line_height,
            cols,
            rows,
        );

        if let Some((drag_sid, drag_btn)) = MOUSE_MODE_DRAG.get()
            && drag_sid == session_id
            && drag_btn == ev.button
        {
            MOUSE_MODE_DRAG.set(None);
            let modes = up_sessions.mode_flags(session_id);
            if modes.mouse_mode
                && !ev.modifiers.shift
                && let Some(bytes) = encode_mouse_event(
                    ev.button,
                    MouseReportKind::Release,
                    cell.0,
                    cell.1,
                    ev.modifiers,
                    modes.sgr_mouse,
                )
            {
                let _ = up_sessions.write_input(session_id, &bytes);
            }
            return;
        }

        if ev.button != MouseButton::Left {
            return;
        }

        let grid_pt = grid_point_for_cell(&up_sessions, session_id, cell, up_snapshot.as_deref());
        match &up_host {
            TerminalHost::Main(ws_entity) => {
                ws_entity.update(cx, |ws, cx| {
                    if let Some((sel_sid, anchor)) = ws.selecting_terminal
                        && sel_sid == session_id
                    {
                        ws.selecting_terminal = None;
                        if anchor != grid_pt {
                            ws.term_selection = Some((session_id, anchor, grid_pt));
                            if ws.core.settings.terminal.copy_on_select {
                                ws.copy_terminal_selection(session_id, cx);
                            }
                        } else {
                            ws.term_selection = None;
                        }
                        cx.notify();
                    }
                });
            }
            TerminalHost::Detached(det_entity) => {
                det_entity.update(cx, |det, cx| {
                    if let Some((sel_sid, anchor)) = det.selecting_terminal
                        && sel_sid == session_id
                    {
                        det.selecting_terminal = None;
                        if anchor != grid_pt {
                            det.term_selection = Some((session_id, anchor, grid_pt));
                            if det.terminal_behavior(cx).copy_on_select {
                                det.copy_selection(cx);
                            }
                        } else {
                            det.term_selection = None;
                        }
                        cx.notify();
                    }
                });
            }
        }
    });

    // ScrollEvent: Ctrl/Cmd-scroll zoom, mouse_mode wheel reporting, or scrollback viewport.
    let scroll_hitbox = prepaint.hitbox.clone();
    let scroll_sessions = el.sessions.clone();
    let scroll_host = el.host.clone();
    window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble
            || !bounds.contains(&ev.position)
            || !scroll_hitbox.should_handle_scroll(window)
        {
            return;
        }

        let delta_lines = scroll_delta_to_lines(ev.delta, line_height);
        if delta_lines == 0 {
            return;
        }

        if ev.modifiers.control || ev.modifiers.platform {
            let delta_px = if delta_lines > 0 { 1.0 } else { -1.0 };
            match &scroll_host {
                TerminalHost::Main(ws_entity) => {
                    ws_entity.update(cx, |ws, cx| {
                        ws.adjust_session_zoom(session_id, delta_px);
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

        let modes = scroll_sessions.mode_flags(session_id);
        if modes.mouse_mode && !ev.modifiers.shift {
            let kind = if delta_lines > 0 {
                MouseReportKind::WheelUp
            } else {
                MouseReportKind::WheelDown
            };
            let cell = point_to_cell(
                ev.position,
                content_origin,
                cell_width,
                line_height,
                cols,
                rows,
            );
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
                    let _ = scroll_sessions.write_input(session_id, &bytes);
                }
            }
            return;
        }

        scroll_sessions.scroll_display(session_id, delta_lines);
        notify_host(&scroll_host, cx);
    });
}

fn notify_host(host: &TerminalHost, cx: &mut gpui::App) {
    match host {
        TerminalHost::Main(ws_entity) => {
            ws_entity.update(cx, |_ws, cx| cx.notify());
        }
        TerminalHost::Detached(det_entity) => {
            det_entity.update(cx, |_det, cx| cx.notify());
        }
    }
}

fn grid_point_for_cell(
    sessions: &SessionManager,
    session_id: Uuid,
    cell: (usize, usize),
    snapshot: Option<&TerminalGridSnapshot>,
) -> GridPoint {
    sessions
        .viewport_to_grid_point(session_id, cell.0, cell.1)
        .unwrap_or_else(|| {
            let offset = snapshot.map_or(0, |s| s.display_offset as i32);
            GridPoint {
                line: cell.1 as i32 - offset,
                col: cell.0,
            }
        })
}

fn point_to_cell(
    pos: Point<Pixels>,
    content_origin: Point<Pixels>,
    cell_width: Pixels,
    line_height: Pixels,
    cols: usize,
    rows: usize,
) -> (usize, usize) {
    let cw = cell_width.as_f32().max(1.0);
    let lh = line_height.as_f32().max(1.0);
    let rel_x = (pos.x - content_origin.x).as_f32();
    let rel_y = (pos.y - content_origin.y).as_f32();

    let max_col = cols.saturating_sub(1);
    let max_row = rows.saturating_sub(1);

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

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/' | ':' | '~' | '@')
}

fn word_bounds_in_snapshot(
    snapshot: &TerminalGridSnapshot,
    row: usize,
    col: usize,
    cols: usize,
) -> (usize, usize) {
    let Some(row_cells) = snapshot.lines.get(row) else {
        return (col, col);
    };
    if row_cells.is_empty() {
        return (0, 0);
    }

    let max_end = row_cells.len().min(cols).saturating_sub(1);
    let idx = col.min(max_end);
    let target = sanitize_cell_char(row_cells[idx].ch);
    let target_is_word = is_word_char(target);
    let target_is_space = target.is_whitespace();

    let matches_class = |ch: char| {
        if target_is_word {
            is_word_char(ch)
        } else if target_is_space {
            ch.is_whitespace()
        } else {
            !is_word_char(ch) && !ch.is_whitespace()
        }
    };

    let mut start = idx;
    while start > 0 && matches_class(sanitize_cell_char(row_cells[start - 1].ch)) {
        start -= 1;
    }
    let mut end = idx;
    while end < max_end && matches_class(sanitize_cell_char(row_cells[end + 1].ch)) {
        end += 1;
    }
    (start, end)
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
