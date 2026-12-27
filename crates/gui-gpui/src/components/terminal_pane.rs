//! Minimal GPU terminal pane chrome wrapping `TerminalElement` with 28px header,
//! copy-selection action, OSC 9;4 progress bar, and OSC 133 error diagnosis footer.

use bayesian_ssh::services::ai::synthesis::{ErrorDiagnosisRequest, diagnose_offline_heuristics};
use bssh_gui_core::events::PqcBadge;
use bssh_gui_core::osc::{CommandBlock, OscProgress, ProgressState};
use bssh_gui_core::terminal::SessionManager;
use bssh_gui_core::theme::ThemePalette;
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, MouseButton, div, prelude::*, px, relative,
};
use uuid::Uuid;

use crate::app::BsshWorkspace;
use crate::components::badges::{pqc_badge, status_dot, tinted_button};
use crate::components::terminal_element::TerminalElement;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, hex_alpha, icon};

/// Props controlling a rendered GPU terminal pane instance.
pub struct TerminalPaneSpec {
    pub id_prefix: &'static str,
    pub session_id: Uuid,
    pub title: String,
    pub route: String,
    pub pqc: PqcBadge,
    pub font_size: f32,
    pub line_height: f32,
    pub focused: bool,
    pub detached: bool,
    pub foreign_workspace: Option<String>,
    pub sessions: SessionManager,
    pub palette: ThemePalette,
    pub selection: Option<((usize, usize), (usize, usize))>,
    pub progress: Option<OscProgress>,
    pub last_command: Option<CommandBlock>,
}

/// Renders a crisp GPU terminal pane powered directly by `TerminalElement`.
pub fn render_terminal_pane(
    spec: TerminalPaneSpec,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let border_col = if spec.focused {
        tokens.tint(tokens.accent_sage, 0.55)
    } else {
        tokens.border_subtle
    };
    let sid = spec.session_id;
    let hover_wash = tokens.hover_wash();
    let workspace = cx.entity();

    let mut header_actions = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .flex_shrink_0();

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
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    let text = this.core.sessions.extract_text(sid, start, end);
                    if !text.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        this.push_toast("Copied terminal selection to clipboard");
                    }
                    this.term_selection = None;
                    this.selecting_terminal = None;
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(icon("copy", 12.0, tokens.accent_sage)),
        );
    }

    let is_detached = spec.detached;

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
                    this.core.close_session_and_refocus(sid);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(icon("x", 13.0, tokens.text_muted)),
        );

    // Minimal 28px pane header
    let header = div()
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
                        .child(spec.title),
                )
                .when_some(spec.foreign_workspace, |el, env_name| {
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
                        .child(spec.route),
                ),
        )
        .child(header_actions);

    let mut container = div()
        .id((spec.id_prefix, 0usize))
        .flex()
        .flex_col()
        .w_full()
        .h_full()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        .rounded(px(8.0))
        .bg(tokens.bg_base)
        .border_1()
        .border_color(border_col)
        .child(header);

    // Optional 2px OSC 9;4 progress bar immediately under pane header
    if let Some(ref prog) = spec.progress
        && !matches!(prog.state, ProgressState::Hidden)
    {
        container = container.child(render_osc_progress_bar(prog, tokens));
    }

    // Main GPU terminal canvas filling 100% of remaining width & height
    let terminal_body = if is_detached {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .h_full()
            .items_center()
            .justify_center()
            .gap(px(10.0))
            .p(px(16.0))
            .bg(tokens.bg_base)
            .child(icon("external-link", 18.0, tokens.accent_steel))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(tokens.text_secondary)
                    .child("Session open in detached popout window"),
            )
            .child(
                tinted_button(
                    format!("{}-reattach", spec.id_prefix),
                    "Reattach Here",
                    tokens.accent_sage,
                    tokens,
                )
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    this.reattach_session(sid, window, cx);
                    cx.notify();
                })),
            )
    } else {
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .h_full()
            .overflow_hidden()
            .child(TerminalElement::new(
                sid,
                spec.sessions,
                spec.palette,
                *tokens,
                spec.font_size,
                spec.line_height,
                spec.focused,
                spec.selection,
                workspace,
            ))
    };
    container = container.child(terminal_body);

    // Optional OSC 133 error footer + 1-click Diagnose Error
    if let Some(ref cmd) = spec.last_command {
        container = container.child(render_osc_command_banner(
            spec.id_prefix,
            sid,
            cmd,
            tokens,
            cx,
        ));
    }

    container.into_any_element()
}

fn render_osc_progress_bar(prog: &OscProgress, tokens: &PaletteTokens) -> AnyElement {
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

fn render_osc_command_banner(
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
            hex_alpha(0xC47070, 0.10)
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
                let result = this
                    .core
                    .diagnose_last_error(session_id)
                    .unwrap_or_else(|| {
                        let req = ErrorDiagnosisRequest {
                            command: cmd_text.clone(),
                            exit_code,
                            cwd: cwd.clone(),
                            host_os: None,
                            host_kind: None,
                            output_tail: output_tail.clone(),
                        };
                        diagnose_offline_heuristics(&req, &[])
                    });
                this.push_toast(format!(
                    "Diagnosis: {} ({} secrets redacted)",
                    result.root_cause, result.redactions_applied
                ));
                this.last_diagnosis = Some(result);
                cx.notify();
            })),
        );
    }

    row.into_any_element()
}
