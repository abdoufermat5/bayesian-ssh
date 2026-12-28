//! Shared UI primitives and save action helper for the Scheduler Job Builder.

use gpui::{Context, FontWeight, Rgba, div, prelude::*, px};

use super::super::state::{SchedulerField, SchedulerViewState};
use crate::app::BsshWorkspace;
use crate::components::badges::section_eyebrow;
use crate::components::text_input::{TextFieldState, render_text_field};
use crate::theme_bridge::{PaletteTokens, icon};

pub(super) fn save_builder_job(ws: &mut BsshWorkspace, existing_id: Option<uuid::Uuid>) {
    match ws.scheduler.build_job(existing_id) {
        Ok((job, webhook_url, webhook_bearer)) => {
            let job_id = job.id;
            let res = if existing_id.is_some() {
                ws.core
                    .update_scheduled_job(job, webhook_url, webhook_bearer)
            } else {
                ws.core
                    .create_scheduled_job(job, webhook_url, webhook_bearer)
            };
            match res {
                Ok(_) => {
                    ws.scheduler.editing_job_id = Some(job_id);
                    ws.scheduler.selected_job_id = Some(job_id);
                    ws.scheduler.creating_new = false;
                    ws.scheduler.form_error = None;
                    ws.scheduler.webhook_url_field.clear();
                    ws.scheduler.webhook_bearer_field.clear();
                    ws.push_toast(if existing_id.is_some() {
                        "Scheduled job updated"
                    } else {
                        "Scheduled job created"
                    });
                }
                Err(err) => {
                    let msg = format!("{err}");
                    ws.scheduler.form_error = Some(msg.clone());
                    ws.push_toast(format!("Save failed: {msg}"));
                }
            }
        }
        Err(msg) => {
            ws.scheduler.form_error = Some(msg);
        }
    }
}

pub(super) fn section_box(
    title: &'static str,
    icon_name: &'static str,
    tokens: &PaletteTokens,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .p(px(12.0))
        .gap(px(8.0))
        .rounded(px(9.0))
        .bg(tokens.tint(tokens.bg_base, 0.45))
        .border_1()
        .border_color(tokens.border_subtle)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(icon(icon_name, 12.0, tokens.accent_sage))
                .child(section_eyebrow(title, tokens)),
        )
}

#[expect(
    clippy::too_many_arguments,
    reason = "builder text field row helper carries label, state, focus flag, field id, icon, and GPUI context"
)]
pub(super) fn field_row(
    id: &'static str,
    label: &'static str,
    state: &TextFieldState,
    focused: bool,
    field: SchedulerField,
    icon_name: Option<&'static str>,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(3.5))
        .child(
            div()
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tokens.text_muted)
                .child(label),
        )
        .child(
            render_text_field(id, state, focused, icon_name, tokens).on_click(cx.listener(
                move |this, _ev, _window, cx| {
                    this.scheduler.active_field = Some(field);
                    cx.notify();
                },
            )),
        )
}

pub(super) fn select_chip(
    id: impl Into<gpui::ElementId>,
    label: impl Into<String>,
    active: bool,
    color: Rgba,
    tokens: &PaletteTokens,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .h(px(24.0))
        .px(px(8.5))
        .rounded(px(6.0))
        .text_size(px(10.5))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .bg(if active {
            tokens.tint(color, 0.16)
        } else {
            tokens.tint(tokens.text_primary, 0.03)
        })
        .border_1()
        .border_color(if active {
            tokens.tint(color, 0.42)
        } else {
            tokens.border_subtle
        })
        .text_color(if active { color } else { tokens.text_muted })
        .whitespace_nowrap()
        .cursor_pointer()
        .child(label.into())
}

pub(super) fn toggle_chip(
    id: &'static str,
    label: &'static str,
    value: bool,
    color: Rgba,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
    setter: fn(&mut SchedulerViewState, bool),
) -> gpui::Stateful<gpui::Div> {
    select_chip(
        id,
        if value {
            format!("✓ {label}")
        } else {
            label.to_string()
        },
        value,
        color,
        tokens,
    )
    .on_click(cx.listener(move |this, _ev, _window, cx| {
        setter(&mut this.scheduler, !value);
        cx.notify();
    }))
}
