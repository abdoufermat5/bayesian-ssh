//! Clean GPU monospace terminal pane with natural click-to-focus, seamless grid rendering,
//! OSC 9;4 progress bar, and OSC 133 error diagnosis footer.

use bayesian_ssh::services::ai::synthesis::{ErrorDiagnosisRequest, diagnose_offline_heuristics};
use bssh_gui_core::events::PqcBadge;
use bssh_gui_core::osc::{CommandBlock, OscProgress, ProgressState};
use bssh_gui_core::terminal::{TerminalCellSnapshot, TerminalGridSnapshot};
use gpui::{AnyElement, Context, FontWeight, MouseButton, Rgba, div, prelude::*, px, relative};
use uuid::Uuid;

use crate::app::BsshWorkspace;
use crate::components::badges::{pqc_badge, status_dot, tinted_button};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, hex_alpha};

/// Props controlling a rendered terminal pane instance.
pub struct TerminalPaneSpec {
    pub id_prefix: &'static str,
    pub session_id: Option<Uuid>,
    pub title: String,
    pub route: String,
    pub pqc: PqcBadge,
    pub font_size: f32,
    pub focused: bool,
    pub show_popout: bool,
    pub snapshot: Option<TerminalGridSnapshot>,
    pub progress: Option<OscProgress>,
    pub last_command: Option<CommandBlock>,
}

/// Renders a crisp GPU terminal pane. Clicking anywhere inside focuses the pane immediately.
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
    let click_sid = spec.session_id;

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
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _ev, window, cx| {
                if let Some(sid) = click_sid {
                    this.core.set_active_session(sid);
                }
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }),
        );

    // Compact 30px pane header
    let mut header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .h(px(30.0))
        .px(px(10.0))
        .bg(tokens.bg_surface)
        .border_b_1()
        .border_color(tokens.border_subtle)
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(7.0))
                .min_w_0()
                .child(status_dot(
                    if spec.focused {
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
                .child(pqc_badge(&spec.pqc, tokens))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .truncate()
                        .child(spec.route.clone()),
                ),
        );

    if let Some(sid) = spec.session_id {
        let hover_wash = tokens.hover_wash();
        header = header.child(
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
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    this.core.close_session_and_refocus(sid);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(tokens.text_muted)
                        .child("x"),
                ),
        );
    }

    container = container.child(header);

    // Optional OSC 9;4 progress bar immediately under pane header
    if let Some(ref prog) = spec.progress
        && !matches!(prog.state, ProgressState::Hidden)
    {
        container = container.child(render_osc_progress_bar(prog, tokens));
    }

    // Seamless terminal viewport (zero horizontal striping, unique scroll ID per pane)
    let body = if let Some(ref grid) = spec.snapshot {
        render_grid_snapshot(spec.id_prefix, grid, spec.font_size, spec.focused, tokens)
    } else {
        render_empty_terminal(
            spec.id_prefix,
            &spec.title,
            &spec.route,
            spec.font_size,
            tokens,
        )
    };
    container = container.child(body);

    // Optional OSC 133 error footer + 1-click Diagnose Error
    if let Some(ref cmd) = spec.last_command {
        container = container.child(render_osc_command_banner(
            spec.id_prefix,
            spec.session_id,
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

fn render_grid_snapshot(
    id_prefix: &'static str,
    grid: &TerminalGridSnapshot,
    font_size: f32,
    focused: bool,
    tokens: &PaletteTokens,
) -> AnyElement {
    let line_height = (font_size * 1.38).round();
    let mut rows = div()
        .id((id_prefix, 1usize))
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(12.0))
        .py(px(8.0))
        .overflow_y_scroll();

    for (row_idx, line) in grid.lines.iter().enumerate() {
        let mut row_div = div()
            .flex()
            .flex_row()
            .items_center()
            .h(px(line_height))
            .font_family(FONT_MONO)
            .text_size(px(font_size));

        let show_cursor = focused && grid.cursor_row == row_idx;
        let runs = coalesce_cells(line, show_cursor, grid.cursor_col, tokens);
        for run in runs {
            let mut span = div()
                .text_color(run.fg)
                .font_weight(if run.bold {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .whitespace_nowrap();
            if let Some(bg) = run.bg {
                span = span.bg(bg);
            }
            span = span.child(run.text);
            row_div = row_div.child(span);
        }

        rows = rows.child(row_div);
    }

    rows.into_any_element()
}

struct StyledRun {
    text: String,
    fg: Rgba,
    bg: Option<Rgba>,
    bold: bool,
}

fn is_base_bg(bg: Rgba, base: Rgba) -> bool {
    (bg.r - base.r).abs() < 0.02 && (bg.g - base.g).abs() < 0.02 && (bg.b - base.b).abs() < 0.02
}

fn coalesce_cells(
    cells: &[TerminalCellSnapshot],
    has_cursor_row: bool,
    cursor_col: usize,
    tokens: &PaletteTokens,
) -> Vec<StyledRun> {
    // Trim trailing default-background spaces past cursor to avoid unneeded spans.
    let mut last_visible = cells
        .iter()
        .rposition(|c| {
            let (r, g, b, a) = c.bg.as_f32_rgba();
            c.ch != ' ' || (a > 0.01 && !is_base_bg(Rgba { r, g, b, a }, tokens.bg_base))
        })
        .map(|i| i + 1)
        .unwrap_or(0);
    if has_cursor_row {
        last_visible = last_visible.max((cursor_col + 1).min(cells.len()));
    }

    let mut runs: Vec<StyledRun> = Vec::new();

    for (col_idx, cell) in cells.iter().take(last_visible).enumerate() {
        let is_cursor = has_cursor_row && col_idx == cursor_col;
        let fg = if is_cursor {
            tokens.bg_base
        } else {
            let (r, g, b, a) = cell.fg.as_f32_rgba();
            Rgba { r, g, b, a }
        };
        let bg = if is_cursor {
            Some(tokens.accent_sage)
        } else {
            let (r, g, b, a) = cell.bg.as_f32_rgba();
            let candidate = Rgba { r, g, b, a };
            if a > 0.01 && !is_base_bg(candidate, tokens.bg_base) {
                Some(candidate)
            } else {
                None
            }
        };

        if let Some(last) = runs.last_mut()
            && last.fg == fg
            && last.bg == bg
            && last.bold == cell.bold
        {
            last.text.push(cell.ch);
            continue;
        }

        let mut text = String::with_capacity(16);
        text.push(cell.ch);
        runs.push(StyledRun {
            text,
            fg,
            bg,
            bold: cell.bold,
        });
    }

    if runs.is_empty() {
        runs.push(StyledRun {
            text: " ".to_string(),
            fg: tokens.text_primary,
            bg: None,
            bold: false,
        });
    }

    runs
}

fn render_empty_terminal(
    id_prefix: &'static str,
    title: &str,
    route: &str,
    font_size: f32,
    tokens: &PaletteTokens,
) -> AnyElement {
    div()
        .id((id_prefix, 2usize))
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .p(px(16.0))
        .gap(px(6.0))
        .font_family(FONT_MONO)
        .text_size(px(font_size))
        .child(
            div()
                .text_color(tokens.text_secondary)
                .child(format!("{title} · {route}")),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(tokens.text_muted)
                .child("Click + Shell or press ^K to connect to a host."),
        )
        .into_any_element()
}

fn render_osc_command_banner(
    id_prefix: &'static str,
    session_id: Option<Uuid>,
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
                let result = session_id
                    .and_then(|sid| this.core.diagnose_last_error(sid))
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
