//! `MouseDown` handling for terminal panes: scrollbar clicks, hyperlinks, PTY mouse mode,
//! multi-click selection initiation, right-click actions, and middle-click paste.

use bssh_gui_core::terminal::GridPoint;
use gpui::{DispatchPhase, MouseButton, MouseDownEvent, Window, px};

use super::selection::word_bounds_in_snapshot;
use super::{InputMetrics, MOUSE_MODE_DRAG, SCROLLBAR_DRAG, grid_point_for_cell, point_to_cell};
use crate::components::terminal_element::layout::scrollbar_offset_from_y;
use crate::components::terminal_element::{
    SCROLLBAR_TRACK_WIDTH, TerminalElement, TerminalHost, TerminalPrepaintState,
};
use crate::components::terminal_protocol::{
    MouseReportKind, RightClickDecision, encode_mouse_event, resolve_right_click,
};

pub(super) fn register_mouse_down(
    metrics: InputMetrics,
    el: &TerminalElement,
    prepaint: &TerminalPrepaintState,
    window: &mut Window,
) {
    let session_id = metrics.session_id;
    let bounds = metrics.bounds;
    let cols = metrics.cols;
    let rows = metrics.rows;
    let allow_splits = metrics.allow_splits;
    let history_size = metrics.history_size;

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

        let cell = point_to_cell(ev.position, &metrics);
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
                                ws.clear_ai_assistant_focus();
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
                                ws.clear_ai_assistant_focus();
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
                            ws.clear_ai_assistant_focus();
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
                                ws.clear_ai_assistant_focus();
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
                            ws.clear_ai_assistant_focus();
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
                                ws.clear_ai_assistant_focus();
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
                            ws.clear_ai_assistant_focus();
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
}
