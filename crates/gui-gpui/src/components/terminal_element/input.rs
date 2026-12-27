//! Mouse selection (click, drag, double/triple click), scrollback wheel, and cell hit-testing.

use bssh_gui_core::terminal::TerminalGridSnapshot;
use gpui::{
    Bounds, DispatchPhase, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, ScrollDelta, ScrollEvent, Window,
};

use super::layout::sanitize_cell_char;
use super::{TerminalElement, TerminalHost, TerminalPrepaintState};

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

    // MouseDown: focus workspace + activate session + start drag / word / line selection.
    let down_snapshot = prepaint.snapshot.clone();
    let down_hitbox = prepaint.hitbox.clone();
    let down_host = el.host.clone();
    window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble
            || ev.button != MouseButton::Left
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
        let (next_selecting, next_selection) = match ev.click_count {
            2 => {
                let (start_col, end_col) = down_snapshot
                    .as_deref()
                    .map(|snap| word_bounds_in_snapshot(snap, cell.1, cell.0, cols))
                    .unwrap_or((cell.0, cell.0));
                (
                    None,
                    Some((session_id, (start_col, cell.1), (end_col, cell.1))),
                )
            }
            count if count >= 3 => {
                let max_col = cols.saturating_sub(1);
                (None, Some((session_id, (0, cell.1), (max_col, cell.1))))
            }
            _ => (Some((session_id, cell)), Some((session_id, cell, cell))),
        };
        match &down_host {
            TerminalHost::Main(ws_entity) => {
                ws_entity.update(cx, |ws, cx| {
                    ws.core.set_active_session(session_id);
                    window.focus(&ws.focus_handle, cx);
                    ws.selecting_terminal = next_selecting;
                    ws.term_selection = next_selection;
                    cx.notify();
                });
            }
            TerminalHost::Detached(det_entity) => {
                det_entity.update(cx, |det, cx| {
                    window.focus(&det.focus_handle, cx);
                    det.selecting_terminal = next_selecting;
                    det.term_selection = next_selection;
                    cx.notify();
                });
            }
        }
    });

    // MouseMove: live drag selection extending smoothly to edge even outside bounds.
    let move_host = el.host.clone();
    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _window, cx| {
        if phase != DispatchPhase::Bubble || !ev.dragging() {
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
        match &move_host {
            TerminalHost::Main(ws_entity) => {
                ws_entity.update(cx, |ws, cx| {
                    if let Some((sel_sid, anchor)) = ws.selecting_terminal
                        && sel_sid == session_id
                    {
                        let next = Some((session_id, anchor, cell));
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
                        let next = Some((session_id, anchor, cell));
                        if det.term_selection != next {
                            det.term_selection = next;
                            cx.notify();
                        }
                    }
                });
            }
        }
    });

    // MouseUp: finalize drag selection; clear selection if click had zero drag span.
    let up_host = el.host.clone();
    window.on_mouse_event(move |ev: &MouseUpEvent, phase, _window, cx| {
        if phase != DispatchPhase::Bubble || ev.button != MouseButton::Left {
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
        match &up_host {
            TerminalHost::Main(ws_entity) => {
                ws_entity.update(cx, |ws, cx| {
                    if let Some((sel_sid, anchor)) = ws.selecting_terminal
                        && sel_sid == session_id
                    {
                        ws.selecting_terminal = None;
                        ws.term_selection = (anchor != cell).then_some((session_id, anchor, cell));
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
                        det.term_selection = (anchor != cell).then_some((session_id, anchor, cell));
                        cx.notify();
                    }
                });
            }
        }
    });

    // ScrollEvent: scroll terminal viewport through scrollback history.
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
        if delta_lines != 0 {
            scroll_sessions.scroll_display(session_id, delta_lines);
            match &scroll_host {
                TerminalHost::Main(ws_entity) => {
                    ws_entity.update(cx, |_ws, cx| cx.notify());
                }
                TerminalHost::Detached(det_entity) => {
                    det_entity.update(cx, |_det, cx| cx.notify());
                }
            }
        }
    });

    // Clip all GPU drawing strictly to the terminal viewport bounds.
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
