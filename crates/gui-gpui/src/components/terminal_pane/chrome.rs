//! Terminal pane 28px header bar, OSC 9;4 progress bar, and OSC 133 command status banner.

use bayesian_ssh::services::ai::synthesis::ErrorDiagnosisRequest;
use bssh_gui_core::osc::{CommandBlock, OscProgress, ProgressState};
use gpui::{AnyElement, Context, FontWeight, MouseButton, div, prelude::*, px, relative};
use uuid::Uuid;

use super::TerminalPaneSpec;
use crate::app::BsshWorkspace;
use crate::components::badges::{pqc_badge, status_dot, tinted_button};
use crate::components::tooltip::text_tooltip;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_pane_header(
    spec: &TerminalPaneSpec,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let sid = spec.session_id;
    let hover_wash = tokens.hover_wash();
    let is_detached = spec.detached;

    let mut header_actions = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .flex_shrink_0();

    if spec.is_zoomed {
        let zoom_label = format!("{:.0}px", spec.font_size);
        header_actions = header_actions.child(
            div()
                .id((spec.id_prefix, 11usize))
                .flex()
                .items_center()
                .justify_center()
                .h(px(20.0))
                .px(px(6.0))
                .rounded(px(4.0))
                .bg(tokens.tint(tokens.accent_sage, 0.12))
                .border_1()
                .border_color(tokens.tint(tokens.accent_sage, 0.30))
                .font_family(FONT_MONO)
                .text_size(px(9.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tokens.accent_sage)
                .cursor_pointer()
                .tooltip(text_tooltip("Reset terminal zoom", tokens))
                .hover(move |s| s.bg(hover_wash))
                .on_mouse_down(MouseButton::Left, |_ev, _w, cx| {
                    cx.stop_propagation();
                })
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    this.reset_session_zoom(sid);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(zoom_label),
        );
    }

    if let Some((start, end)) = spec.selection
        && start != end
    {
        header_actions = header_actions.child(
            div()
                .id((spec.id_prefix, 8usize))
                .flex()
                .items_center()
                .justify_center()
                .w(px(20.0))
                .h(px(20.0))
                .rounded(px(4.0))
                .bg(tokens.tint(tokens.accent_sage, 0.14))
                .cursor_pointer()
                .tooltip(text_tooltip("Copy terminal selection", tokens))
                .hover(move |s| s.bg(hover_wash))
                .on_mouse_down(MouseButton::Left, |_ev, _w, cx| {
                    cx.stop_propagation();
                })
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    let _ = this.copy_terminal_selection(sid, cx);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(icon("copy", 12.0, tokens.accent_sage)),
        );
    }

    header_actions = header_actions
        .child(
            div()
                .id((spec.id_prefix, 10usize))
                .flex()
                .items_center()
                .justify_center()
                .w(px(20.0))
                .h(px(20.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .tooltip(text_tooltip(
                    if is_detached {
                        "Reattach terminal window"
                    } else {
                        "Detach terminal to floating window"
                    },
                    tokens,
                ))
                .hover(move |s| s.bg(hover_wash))
                .on_mouse_down(MouseButton::Left, |_ev, _w, cx| {
                    cx.stop_propagation();
                })
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    if this.is_session_detached(sid) {
                        this.reattach_session(sid, window, cx);
                    } else {
                        this.detach_session(sid, cx);
                    }
                    cx.notify();
                }))
                .child(icon(
                    if is_detached {
                        "dock-in"
                    } else {
                        "external-link"
                    },
                    12.0,
                    if is_detached {
                        tokens.accent_sage
                    } else {
                        tokens.text_muted
                    },
                )),
        )
        .child(
            div()
                .id((spec.id_prefix, 9usize))
                .flex()
                .items_center()
                .justify_center()
                .w(px(20.0))
                .h(px(20.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .tooltip(text_tooltip("Close terminal session", tokens))
                .hover(move |s| s.bg(hover_wash))
                .on_mouse_down(MouseButton::Left, |_ev, _w, cx| {
                    cx.stop_propagation();
                })
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    if let Some(handle) = this.detached_windows.remove(&sid) {
                        let _ = handle.update(cx, |_det, popout_window, _cx| {
                            popout_window.remove_window();
                        });
                    }
                    if this.term_selection.is_some_and(|(s, _, _)| s == sid) {
                        this.term_selection = None;
                    }
                    if this.selecting_terminal.is_some_and(|(s, _)| s == sid) {
                        this.selecting_terminal = None;
                    }
                    this.term_search.remove(&sid);
                    this.term_zoom.remove(&sid);
                    this.visual_bell_until.remove(&sid);
                    if this.hovered_link.as_ref().is_some_and(|(s, _)| *s == sid) {
                        this.hovered_link = None;
                    }
                    crate::components::terminal_element::evict_terminal_row_cache(sid);
                    this.core.close_session_and_refocus(sid);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(icon("x", 13.0, tokens.text_muted)),
        );

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .h(px(28.0))
        .px(px(10.0))
        .bg(tokens.bg_surface)
        .border_b_1()
        .border_color(tokens.border_subtle)
        .flex_shrink_0()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _ev, window, cx| {
                this.clear_ai_assistant_focus();
                this.core.set_active_session(sid);
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(7.0))
                .min_w_0()
                .child(status_dot(
                    if spec.foreign_workspace.is_some() {
                        tokens.ai_amber
                    } else if spec.focused {
                        tokens.accent_sage
                    } else {
                        tokens.text_muted
                    },
                    5.5,
                ))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if spec.focused {
                            tokens.text_primary
                        } else {
                            tokens.text_secondary
                        })
                        .whitespace_nowrap()
                        .child(spec.title.clone()),
                )
                .when_some(spec.foreign_workspace.clone(), |el, env_name| {
                    el.child(
                        div()
                            .px(px(5.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(tokens.tint(tokens.ai_amber, 0.16))
                            .border_1()
                            .border_color(tokens.tint(tokens.ai_amber, 0.36))
                            .font_family(FONT_MONO)
                            .text_size(px(9.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tokens.ai_amber)
                            .flex_shrink_0()
                            .child(format!("ENV: {env_name}")),
                    )
                })
                .child(pqc_badge(&spec.pqc, tokens))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .truncate()
                        .child(spec.route.clone()),
                ),
        )
        .child(header_actions)
        .into_any_element()
}

pub(super) fn render_osc_progress_bar(prog: &OscProgress, tokens: &PaletteTokens) -> AnyElement {
    let color = match prog.state {
        ProgressState::Error => tokens.status_err,
        ProgressState::Paused => tokens.ai_amber,
        ProgressState::Indeterminate => tokens.accent_steel,
        _ => tokens.accent_sage,
    };
    let frac = (prog.percent.unwrap_or(50).clamp(0, 100) as f32 / 100.0).max(0.06);

    div()
        .w_full()
        .h(px(2.0))
        .bg(tokens.tint(tokens.text_primary, 0.06))
        .flex_shrink_0()
        .child(div().h_full().w(relative(frac)).bg(color))
        .into_any_element()
}

pub(super) fn render_osc_command_banner(
    id_prefix: &'static str,
    session_id: Uuid,
    cmd: &CommandBlock,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let failed = cmd.exit_code.unwrap_or(0) != 0;
    let status_color = if failed {
        tokens.status_err
    } else {
        tokens.status_ok
    };
    let exit_text = match cmd.exit_code {
        Some(0) => "exit 0".to_string(),
        Some(code) => format!("exit {code}"),
        None => "running".to_string(),
    };
    let duration_text = cmd
        .finished_at
        .map(|done| {
            let ms = (done - cmd.started_at).num_milliseconds().max(0);
            format!("{ms} ms")
        })
        .unwrap_or_else(|| "live".to_string());

    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(10.0))
        .py(px(6.0))
        .gap(px(8.0))
        .bg(if failed {
            tokens.tint(tokens.status_err, 0.10)
        } else {
            tokens.bg_surface
        })
        .border_t_1()
        .border_color(if failed {
            tokens.tint(tokens.status_err, 0.35)
        } else {
            tokens.border_subtle
        })
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(status_color)
                        .whitespace_nowrap()
                        .child(exit_text),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(tokens.text_secondary)
                        .truncate()
                        .child(cmd.command.clone()),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(tokens.text_muted)
                        .whitespace_nowrap()
                        .child(duration_text),
                ),
        );

    if failed {
        let cmd_text = cmd.command.clone();
        let exit_code = cmd.exit_code.unwrap_or(1);
        let output_tail = cmd.output_tail.clone();
        let cwd = cmd.cwd.clone();
        row = row.child(
            tinted_button(
                format!("{id_prefix}-diagnose-err"),
                "Diagnose Error",
                tokens.ai_amber,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                let req = this
                    .core
                    .build_diagnosis_request(session_id)
                    .unwrap_or_else(|| ErrorDiagnosisRequest {
                        command: cmd_text.clone(),
                        exit_code,
                        cwd: cwd.clone(),
                        host_os: None,
                        host_kind: None,
                        output_tail: output_tail.clone(),
                    });
                this.core.ai_control.diagnose_error_async(req);
                if let Some(instant) = this.core.ai_control.synthesis_state().latest_diagnosis {
                    this.last_diagnosis = Some(instant);
                }
                cx.notify();
            })),
        );
    }

    row.into_any_element()
}
