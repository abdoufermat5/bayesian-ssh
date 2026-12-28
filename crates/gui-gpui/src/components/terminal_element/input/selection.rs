//! `MouseMove` / `MouseUp` handling for drag selection, auto-scroll, scrollbar scrubbing,
//! PTY mouse drag/release forwarding, hyperlink hover tracking, and word boundary lookup.

use bssh_gui_core::terminal::TerminalGridSnapshot;
use gpui::{DispatchPhase, MouseButton, MouseMoveEvent, MouseUpEvent, Window};

use super::{
    InputMetrics, MOUSE_MODE_DRAG, SCROLLBAR_DRAG, grid_point_for_cell, notify_host, point_to_cell,
};
use crate::components::terminal_element::layout::{sanitize_cell_char, scrollbar_offset_from_y};
use crate::components::terminal_element::{TerminalElement, TerminalHost, TerminalPrepaintState};
use crate::components::terminal_protocol::{MouseReportKind, encode_mouse_event};

pub(super) fn register_mouse_move(
    metrics: InputMetrics,
    el: &TerminalElement,
    prepaint: &TerminalPrepaintState,
    window: &mut Window,
) {
    let session_id = metrics.session_id;
    let bounds = metrics.bounds;
    let rows = metrics.rows;
    let history_size = metrics.history_size;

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

            let cell = point_to_cell(ev.position, &metrics);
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
            let cell = point_to_cell(ev.position, &metrics);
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
}

pub(super) fn register_mouse_up(
    metrics: InputMetrics,
    el: &TerminalElement,
    prepaint: &TerminalPrepaintState,
    window: &mut Window,
) {
    let session_id = metrics.session_id;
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

        let cell = point_to_cell(ev.position, &metrics);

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
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/' | ':' | '~' | '@')
}

pub(super) fn word_bounds_in_snapshot(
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
