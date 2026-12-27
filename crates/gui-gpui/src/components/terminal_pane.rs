//! GPU monospace terminal pane with OSC 9;4 progress bar, OSC 133 command block status,
//! 1-click AI Error Diagnosis button, and Popout Detach action.

use bayesian_ssh::services::ai::synthesis::{ErrorDiagnosisRequest, diagnose_offline_heuristics};
use bssh_gui_core::events::PqcBadge;
use bssh_gui_core::osc::{CommandBlock, OscProgress, ProgressState};
use bssh_gui_core::terminal::{TerminalCellSnapshot, TerminalGridSnapshot};
use gpui::{AnyElement, Context, FontWeight, Rgba, div, prelude::*, px, relative};
use uuid::Uuid;

use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, pqc_badge, status_dot, tinted_button};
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

/// Renders a sculpted GPU terminal pane.
pub fn render_terminal_pane(
    spec: TerminalPaneSpec,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let border_col = if spec.focused {
        tokens.border_strong
    } else {
        tokens.border_subtle
    };

    let mut container = div()
        .flex()
        .flex_col()
        .w_full()
        .h_full()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        .rounded(px(12.0))
        .bg(tokens.terminal_bg())
        .border_1()
        .border_color(border_col);

    // Header chrome
    let mut header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .h(px(34.0))
        .px(px(12.0))
        .bg(tokens.tint(tokens.bg_surface, 0.72))
        .border_b_1()
        .border_color(tokens.border_subtle)
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .child(status_dot(
                    if spec.focused {
                        tokens.accent_sage
                    } else {
                        tokens.text_muted
                    },
                    6.0,
                ))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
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

    if spec.show_popout {
        let title_for_toast = spec.title.clone();
        header = header.child(
            ghost_button(
                format!("{}-popout", spec.id_prefix),
                "Popout Detach",
                tokens.text_secondary,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                this.push_toast(format!("Detached {title_for_toast} into native GPU window"));
                cx.notify();
            })),
        );
    }

    container = container.child(header);

    // Optional OSC 9;4 progress bar immediately under pane header
    if let Some(ref prog) = spec.progress
        && !matches!(prog.state, ProgressState::Hidden)
    {
        container = container.child(render_osc_progress_bar(prog, tokens));
    }

    // Terminal grid body
    let body = if let Some(ref grid) = spec.snapshot {
        render_grid_snapshot(grid, spec.font_size, tokens)
    } else {
        render_default_terminal_buffer(&spec.title, &spec.route, spec.font_size, tokens)
    };
    container = container.child(body);

    // Optional OSC 133 command status footer + 1-click Diagnose Error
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
        .h(px(2.5))
        .bg(tokens.tint(tokens.text_primary, 0.06))
        .flex_shrink_0()
        .child(div().h_full().w(relative(frac)).bg(color))
        .into_any_element()
}

fn render_grid_snapshot(
    grid: &TerminalGridSnapshot,
    font_size: f32,
    tokens: &PaletteTokens,
) -> AnyElement {
    let line_height = (font_size * 1.48).round();
    let mut rows = div()
        .id("term-grid-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .p(px(12.0))
        .gap(px(2.0))
        .overflow_y_scroll();

    for (row_idx, line) in grid.lines.iter().enumerate() {
        let mut row_div = div()
            .flex()
            .flex_row()
            .items_center()
            .h(px(line_height))
            .font_family(FONT_MONO)
            .text_size(px(font_size));

        // Coalesce consecutive cells with matching fg/bg/bold/cursor into styled runs
        let runs = coalesce_cells(line, grid.cursor_row == row_idx, grid.cursor_col, tokens);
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

fn coalesce_cells(
    cells: &[TerminalCellSnapshot],
    has_cursor_row: bool,
    cursor_col: usize,
    tokens: &PaletteTokens,
) -> Vec<StyledRun> {
    let mut runs: Vec<StyledRun> = Vec::new();

    for (col_idx, cell) in cells.iter().enumerate() {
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
            if a > 0.01 {
                Some(Rgba { r, g, b, a })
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

fn render_default_terminal_buffer(
    title: &str,
    route: &str,
    font_size: f32,
    tokens: &PaletteTokens,
) -> AnyElement {
    let lines: Vec<(&'static str, &str, Rgba)> = vec![
        (
            "OK",
            "handshake: ML-KEM-768 + X25519 hybrid key exchange verified (14.2 ms)",
            tokens.status_ok,
        ),
        ("ROUTE", route, tokens.accent_steel),
        (
            "CMD",
            "bssh@prod-db:~$ systemctl status postgresql@16 --no-pager -l",
            tokens.text_primary,
        ),
        (
            "OUT",
            "  active (running) · wal_level=logical · replication_lag=0.8ms · pqc_mux=on",
            tokens.text_secondary,
        ),
        (
            "CMD",
            "bssh@prod-db:~$ pg_isready -h 127.0.0.1 -p 5432",
            tokens.text_primary,
        ),
        (
            "OUT",
            "  127.0.0.1:5432 - accepting connections",
            tokens.status_ok,
        ),
        (
            "CMD",
            "bssh@prod-db:~$ tail -n 2 /var/log/postgresql/pg.log",
            tokens.text_primary,
        ),
        (
            "ERR",
            "  ERROR: role \"analytics_ro\" password authentication failed (SCRAM-SHA-256)",
            tokens.status_err,
        ),
    ];

    let mut body = div()
        .id("term-default-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .p(px(12.0))
        .gap(px(4.0))
        .font_family(FONT_MONO)
        .text_size(px(font_size))
        .overflow_y_scroll();

    for (tag, text, color) in lines {
        let gutter_color = match tag {
            "OK" => tokens.status_ok,
            "ERR" => tokens.status_err,
            "ROUTE" => tokens.accent_steel,
            "CMD" => tokens.accent_sage,
            _ => tokens.text_muted,
        };
        body = body.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .w(px(42.0))
                        .flex_shrink_0()
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gutter_color)
                        .child(tag),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(color)
                        .whitespace_nowrap()
                        .child(text.to_string()),
                ),
        );
    }

    // Active prompt with block cursor
    body = body.child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .pt(px(4.0))
            .child(
                div()
                    .w(px(42.0))
                    .flex_shrink_0()
                    .text_size(px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens.accent_sage)
                    .child("133;A"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_color(tokens.accent_sage)
                            .child(format!("bssh@{title}:~$ ")),
                    )
                    .child(
                        div()
                            .w(px(8.0))
                            .h(px(font_size + 2.0))
                            .rounded(px(1.5))
                            .bg(tokens.accent_sage),
                    ),
            ),
    );

    body.into_any_element()
}

fn render_osc_command_banner(
    id_prefix: &'static str,
    session_id: Option<Uuid>,
    cmd: &CommandBlock,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let failed = cmd.exit_code.map(|code| code != 0).unwrap_or(false);
    let accent = if failed {
        tokens.status_err
    } else {
        tokens.status_ok
    };
    let status_text = match cmd.exit_code {
        Some(0) => "OSC 133 · exit 0".to_string(),
        Some(code) => format!("OSC 133 · exit {code}"),
        None => "OSC 133 · running".to_string(),
    };

    let mut bar = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(12.0))
        .py(px(6.0))
        .bg(if failed {
            hex_alpha(0xC47070, 0.12)
        } else {
            tokens.tint(tokens.bg_surface, 0.65)
        })
        .border_t_1()
        .border_color(if failed {
            tokens.tint(tokens.status_err, 0.34)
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
                .child(status_dot(accent, 6.0))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(accent)
                        .whitespace_nowrap()
                        .child(status_text),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .text_color(tokens.text_secondary)
                        .truncate()
                        .child(cmd.command.clone()),
                ),
        );

    if failed {
        let fallback_cmd = cmd.clone();
        bar = bar.child(
            tinted_button(
                format!("{id_prefix}-diagnose-btn"),
                "Diagnose Error",
                tokens.ai_amber,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                let result = session_id
                    .and_then(|sid| this.core.diagnose_last_error(sid))
                    .unwrap_or_else(|| {
                        let req = ErrorDiagnosisRequest {
                            command: fallback_cmd.command.clone(),
                            exit_code: fallback_cmd.exit_code.unwrap_or(1),
                            cwd: fallback_cmd.cwd.clone(),
                            host_os: None,
                            host_kind: Some("ssh".to_string()),
                            output_tail: fallback_cmd.output_tail.clone(),
                        };
                        diagnose_offline_heuristics(&req, &[])
                    });
                this.push_toast(format!(
                    "Diagnosed: {} ({} secrets redacted)",
                    result.root_cause, result.redactions_applied
                ));
                this.last_diagnosis = Some(result);
                cx.notify();
            })),
        );
    } else {
        let duration_label = match cmd.finished_at {
            Some(done) => format!("{} ms", (done - cmd.started_at).num_milliseconds().max(0)),
            None => "running".to_string(),
        };
        bar = bar.child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(10.0))
                .text_color(tokens.text_muted)
                .whitespace_nowrap()
                .child(duration_label),
        );
    }

    bar.into_any_element()
}
