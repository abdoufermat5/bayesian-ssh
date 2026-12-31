//! Run inspector panel: summary header, AI Diagnosis card, and copyable target stdout/stderr logs.

use bayesian_ssh::models::{ScheduleRun, ScheduleRunTarget, TargetRunStatus};
use bayesian_ssh::services::ai::synthesis::ErrorDiagnosisResult;
use gpui::{AnyElement, ClipboardItem, Context, FontWeight, Rgba, div, prelude::*, px};

use super::super::job_list::run_status_style;
use super::{format_run_duration, trigger_human_label};
use crate::app::BsshWorkspace;
use crate::components::badges::{icon_button, pill_chip, section_eyebrow, status_dot};
use crate::components::tooltip::text_tooltip;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_run_inspector(
    ws: &BsshWorkspace,
    selected_run: Option<&ScheduleRun>,
    run_job_name: Option<String>,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mut inspector = div()
        .id("sched-history-inspector")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(14.0))
        .gap(px(10.0))
        .overflow_y_scroll();

    if let Some(run) = selected_run {
        let (status_label, status_color) = run_status_style(run.status, tokens);
        let title = run_job_name.unwrap_or_else(|| "Scheduled Job".to_string());
        let ts = ws.core.format_dt_secs(run.started_at);
        let ok_targets = ws
            .scheduler
            .selected_run_targets
            .iter()
            .filter(|t| {
                matches!(
                    t.status,
                    TargetRunStatus::Succeeded | TargetRunStatus::DryRun
                )
            })
            .count();
        let total_targets = ws.scheduler.selected_run_targets.len();

        inspector = inspector.child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .px(px(12.0))
                .py(px(9.0))
                .rounded(px(8.0))
                .bg(tokens.tint(tokens.bg_base, 0.55))
                .border_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .min_w_0()
                        .child(status_dot(status_color, 6.5))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_primary)
                                .truncate()
                                .child(title),
                        )
                        .child(pill_chip(status_label, status_color, tokens))
                        .child(pill_chip(
                            trigger_human_label(run.trigger_kind),
                            tokens.text_secondary,
                            tokens,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .when(total_targets > 0, |el| {
                            el.child(format!("{ok_targets}/{total_targets} targets ok"))
                        })
                        .child(format_run_duration(run.duration_ms))
                        .child(ts),
                ),
        );

        if let Some(diag) = run.ai_diagnosis.as_ref() {
            inspector = inspector.child(render_ai_diagnosis_card(diag, tokens, cx));
        }
    }

    inspector = inspector.child(section_eyebrow("PER-TARGET OUTPUT & LOGS", tokens));

    if ws.scheduler.selected_run_targets.is_empty() {
        inspector = inspector.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .p(px(12.0))
                .rounded(px(8.0))
                .bg(tokens.tint(tokens.bg_base, 0.45))
                .border_1()
                .border_color(tokens.border_subtle)
                .text_size(px(11.0))
                .text_color(tokens.text_muted)
                .child(icon("terminal", 13.0, tokens.text_muted))
                .child("No per-target output recorded for this run yet. Click any run above to refresh logs."),
        );
    } else {
        for (idx, target) in ws.scheduler.selected_run_targets.iter().enumerate() {
            inspector = inspector.child(render_target_card(idx, target, tokens, cx));
        }
    }

    inspector.into_any_element()
}

fn render_ai_diagnosis_card(
    diag: &ErrorDiagnosisResult,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let risk_color = match diag.risk_level.to_ascii_lowercase().as_str() {
        "high" | "critical" => tokens.status_err,
        "medium" => tokens.ai_amber,
        _ => tokens.status_ok,
    };

    div()
        .flex()
        .flex_col()
        .p(px(12.0))
        .gap(px(7.0))
        .rounded(px(9.0))
        .bg(tokens.tint(tokens.ai_amber, 0.08))
        .border_1()
        .border_color(tokens.tint(tokens.ai_amber, 0.30))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(icon("cpu", 13.0, tokens.ai_amber))
                        .child(section_eyebrow("AI DIAGNOSIS", tokens)),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .child(pill_chip(
                            diag.risk_level.to_ascii_uppercase(),
                            risk_color,
                            tokens,
                        ))
                        .when(diag.redactions_applied > 0, |el| {
                            el.child(pill_chip(
                                format!("{} redacted", diag.redactions_applied),
                                tokens.text_muted,
                                tokens,
                            ))
                        }),
                ),
        )
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tokens.text_primary)
                .child(diag.root_cause.clone()),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(tokens.text_secondary)
                .child(diag.explanation.clone()),
        )
        .when_some(diag.suggested_fix.as_ref(), |el, fix| {
            let fix_copy = fix.clone();
            el.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .p(px(8.0))
                    .rounded(px(6.0))
                    .bg(tokens.bg_base)
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(FONT_MONO)
                            .text_size(px(10.5))
                            .text_color(tokens.accent_sage)
                            .child(fix.clone()),
                    )
                    .child(
                        icon_button("sched-copy-fix", "copy", tokens.text_secondary, tokens)
                            .tooltip(text_tooltip("Copy suggested fix", tokens))
                            .on_click(cx.listener(move |this, _ev, _window, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(fix_copy.clone()));
                                this.push_toast("Suggested fix copied");
                                cx.notify();
                            })),
                    ),
            )
        })
        .into_any_element()
}

fn render_target_card(
    idx: usize,
    target: &ScheduleRunTarget,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let (status_label, status_color) = target_status_style(target.status, tokens);

    div()
        .id(("sched-target-card", idx))
        .flex()
        .flex_col()
        .p(px(11.0))
        .gap(px(8.0))
        .rounded(px(9.0))
        .bg(tokens.tint(tokens.bg_base, 0.55))
        .border_1()
        .border_color(tokens.border_subtle)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.5))
                        .min_w_0()
                        .child(icon("server", 12.5, tokens.text_secondary))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_primary)
                                .truncate()
                                .child(target.target_name.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .flex_shrink_0()
                        .child(pill_chip(status_label, status_color, tokens))
                        .when_some(target.exit_code, |el, code| {
                            let c_color = if code == 0 {
                                tokens.status_ok
                            } else {
                                tokens.status_err
                            };
                            el.child(pill_chip(format!("Exit {code}"), c_color, tokens))
                        })
                        .when(target.truncated, |el| {
                            el.child(pill_chip("Truncated", tokens.ai_amber, tokens))
                        })
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.0))
                                .text_color(tokens.text_muted)
                                .child(format_run_duration(target.duration_ms)),
                        ),
                ),
        )
        .when(!target.stdout_text.is_empty(), |el| {
            el.child(output_block(
                ("sched-stdout", idx),
                ("sched-copy-stdout", idx),
                "STDOUT",
                &target.stdout_text,
                tokens.text_secondary,
                tokens,
                cx,
            ))
        })
        .when(!target.stderr_text.is_empty(), |el| {
            el.child(output_block(
                ("sched-stderr", idx),
                ("sched-copy-stderr", idx),
                "STDERR",
                &target.stderr_text,
                tokens.status_err,
                tokens,
                cx,
            ))
        })
        .into_any_element()
}

fn output_block(
    id: (&'static str, usize),
    copy_id: (&'static str, usize),
    label: &'static str,
    text: &str,
    fg: Rgba,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let copy_text = text.to_string();
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(section_eyebrow(label, tokens))
                .child(
                    icon_button(copy_id, "copy", tokens.text_muted, tokens)
                        .tooltip(text_tooltip(format!("Copy {label}"), tokens))
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                            this.push_toast(format!("{label} copied to clipboard"));
                            cx.notify();
                        })),
                ),
        )
        .child(
            div()
                .id(id)
                .max_h(px(200.0))
                .p(px(9.0))
                .rounded(px(6.0))
                .bg(tokens.bg_base)
                .border_1()
                .border_color(tokens.border_subtle)
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .text_color(fg)
                .overflow_y_scroll()
                .child(text.to_string()),
        )
        .into_any_element()
}

fn target_status_style(status: TargetRunStatus, tokens: &PaletteTokens) -> (&'static str, Rgba) {
    match status {
        TargetRunStatus::Succeeded => ("Succeeded", tokens.status_ok),
        TargetRunStatus::Failed => ("Failed", tokens.status_err),
        TargetRunStatus::TimedOut => ("Timed Out", tokens.status_err),
        TargetRunStatus::AuthRequired => ("Auth Required", tokens.ai_amber),
        TargetRunStatus::PendingChangeBlocked => ("Pending Approval", tokens.ai_amber),
        TargetRunStatus::ProdBlocked => ("Blocked (Prod)", tokens.status_err),
        TargetRunStatus::DryRun => ("Dry Run", tokens.accent_steel),
    }
}
