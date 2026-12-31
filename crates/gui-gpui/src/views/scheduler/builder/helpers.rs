//! Shared UI primitives and save action helper for the Scheduler workbench.

use gpui::{Context, Div, ElementId, FontWeight, Rgba, Stateful, div, prelude::*, px};

use super::super::state::{SchedulerField, SchedulerViewState};
use crate::app::BsshWorkspace;
use crate::components::badges::section_eyebrow;
use crate::components::text_input::{TextFieldState, render_secret_field, render_text_field};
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

/// Primary Alabaster CTA button with a leading SVG icon (icon on the LEFT of the label).
pub(crate) fn primary_icon_button(
    id: impl Into<ElementId>,
    icon_name: &'static str,
    label: impl Into<String>,
    tokens: &PaletteTokens,
) -> Stateful<Div> {
    let hover_bg = tokens.tint(tokens.cta_bg, 0.88);
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .h(px(30.0))
        .px(px(12.0))
        .rounded(px(7.0))
        .bg(tokens.cta_bg)
        .border_1()
        .border_color(tokens.tint(tokens.cta_bg, 0.96))
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(tokens.cta_fg)
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .child(icon(icon_name, 13.0, tokens.cta_fg))
        .child(label.into())
}

/// Subtle hairline ghost button with a leading SVG icon.
pub(crate) fn ghost_icon_button(
    id: impl Into<ElementId>,
    icon_name: &'static str,
    label: impl Into<String>,
    fg: Rgba,
    tokens: &PaletteTokens,
) -> Stateful<Div> {
    let hover_bg = tokens.hover_wash();
    let hover_border = tokens.border_strong;
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(5.5))
        .h(px(28.0))
        .px(px(10.0))
        .rounded(px(6.0))
        .bg(tokens.tint(fg, 0.04))
        .border_1()
        .border_color(tokens.border_subtle)
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg).border_color(hover_border))
        .child(icon(icon_name, 12.5, fg))
        .child(label.into())
}

/// Semantic tinted action button with a leading SVG icon.
pub(crate) fn tinted_icon_button(
    id: impl Into<ElementId>,
    icon_name: &'static str,
    label: impl Into<String>,
    accent: Rgba,
    tokens: &PaletteTokens,
) -> Stateful<Div> {
    let hover_bg = tokens.tint(accent, 0.20);
    let hover_border = tokens.tint(accent, 0.48);
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(5.5))
        .h(px(28.0))
        .px(px(10.5))
        .rounded(px(6.0))
        .bg(tokens.tint(accent, 0.12))
        .border_1()
        .border_color(tokens.tint(accent, 0.34))
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(accent)
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg).border_color(hover_border))
        .child(icon(icon_name, 12.5, accent))
        .child(label.into())
}

/// Tactile pill toggle switch (30x17px track with sliding 13px thumb).
pub(crate) fn toggle_switch(
    id: impl Into<ElementId>,
    checked: bool,
    accent: Rgba,
    tokens: &PaletteTokens,
) -> Stateful<Div> {
    let track_bg = if checked {
        tokens.tint(accent, 0.28)
    } else {
        tokens.tint(tokens.text_primary, 0.08)
    };
    let track_border = if checked {
        tokens.tint(accent, 0.60)
    } else {
        tokens.border_subtle
    };
    let thumb_bg = if checked { accent } else { tokens.text_muted };

    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .when(checked, |el| el.justify_end())
        .when(!checked, |el| el.justify_start())
        .w(px(32.0))
        .h(px(18.0))
        .px(px(2.5))
        .rounded_full()
        .bg(track_bg)
        .border_1()
        .border_color(track_border)
        .flex_shrink_0()
        .cursor_pointer()
        .child(div().w(px(12.0)).h(px(12.0)).rounded_full().bg(thumb_bg))
}

/// Structured switch setting row with title, helper description, and right-aligned toggle.
#[expect(
    clippy::too_many_arguments,
    reason = "switch row helper takes id, title, subtitle, value, accent color, tokens, context, and state setter"
)]
pub(super) fn switch_row(
    id: &'static str,
    title: &'static str,
    subtitle: &'static str,
    value: bool,
    accent: Rgba,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
    setter: fn(&mut SchedulerViewState, bool),
) -> Stateful<Div> {
    let hover_wash = tokens.hover_wash();
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .px(px(10.0))
        .py(px(8.0))
        .rounded(px(7.0))
        .bg(if value {
            tokens.tint(accent, 0.06)
        } else {
            tokens.tint(tokens.text_primary, 0.02)
        })
        .border_1()
        .border_color(if value {
            tokens.tint(accent, 0.24)
        } else {
            tokens.border_subtle
        })
        .cursor_pointer()
        .hover(move |s| s.bg(hover_wash))
        .on_click(cx.listener(move |this, _ev, _window, cx| {
            setter(&mut this.scheduler, !value);
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(1.5))
                .min_w_0()
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_primary)
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child(subtitle),
                ),
        )
        .child(toggle_switch((id, 1usize), value, accent, tokens))
}

/// Clean recessed section panel with optional subtitle.
pub(super) fn section_box(
    title: &'static str,
    subtitle: &'static str,
    icon_name: &'static str,
    tokens: &PaletteTokens,
) -> Div {
    div()
        .flex()
        .flex_col()
        .p(px(14.0))
        .gap(px(10.0))
        .rounded(px(9.0))
        .bg(tokens.tint(tokens.bg_base, 0.52))
        .border_1()
        .border_color(tokens.border_subtle)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.5))
                        .child(icon(icon_name, 13.0, tokens.accent_sage))
                        .child(section_eyebrow(title, tokens)),
                )
                .when(!subtitle.is_empty(), |el| {
                    el.child(
                        div()
                            .text_size(px(10.5))
                            .text_color(tokens.text_muted)
                            .child(subtitle),
                    )
                }),
        )
}

/// Labeled single-line text input row.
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
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tokens.text_secondary)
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

/// Labeled masked secret input row (bullets only; never shows cleartext).
#[expect(
    clippy::too_many_arguments,
    reason = "builder secret field row helper carries label, state, focus flag, field id, icon, and GPUI context"
)]
pub(super) fn secret_field_row(
    id: &'static str,
    label: &'static str,
    state: &TextFieldState,
    focused: bool,
    field: SchedulerField,
    icon_name: Option<&'static str>,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tokens.text_secondary)
                .child(label),
        )
        .child(
            render_secret_field(id, state, focused, icon_name, tokens).on_click(cx.listener(
                move |this, _ev, _window, cx| {
                    this.scheduler.active_field = Some(field);
                    cx.notify();
                },
            )),
        )
}

/// Segmented option button inside a recessed track container.
pub(super) fn segment_button(
    id: impl Into<ElementId>,
    label: impl Into<String>,
    active: bool,
    tokens: &PaletteTokens,
) -> Stateful<Div> {
    let hover_wash = tokens.hover_wash();
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(5.0))
        .h(px(26.0))
        .px(px(10.0))
        .rounded(px(5.5))
        .bg(if active {
            tokens.bg_elevated
        } else {
            tokens.tint(tokens.text_primary, 0.0)
        })
        .border_1()
        .border_color(if active {
            tokens.border_strong
        } else {
            tokens.tint(tokens.border_subtle, 0.0)
        })
        .text_size(px(11.5))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(if active {
            tokens.text_primary
        } else {
            tokens.text_secondary
        })
        .whitespace_nowrap()
        .cursor_pointer()
        .when(!active, |el| el.hover(move |s| s.bg(hover_wash)))
        .child(label.into())
}

/// Subtle recessed container for a segmented control group.
pub(super) fn segment_track(tokens: &PaletteTokens) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .p(px(2.5))
        .rounded(px(7.5))
        .bg(tokens.bg_base)
        .border_1()
        .border_color(tokens.border_subtle)
}

/// Selectable chip used for tag/group/host/preset picks with clean hover state.
pub(super) fn select_chip(
    id: impl Into<ElementId>,
    label: impl Into<String>,
    active: bool,
    color: Rgba,
    tokens: &PaletteTokens,
) -> Stateful<Div> {
    let hover_wash = tokens.hover_wash();
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.5))
        .h(px(26.0))
        .px(px(9.0))
        .rounded(px(6.0))
        .text_size(px(11.0))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .bg(if active {
            tokens.tint(color, 0.14)
        } else {
            tokens.tint(tokens.text_primary, 0.03)
        })
        .border_1()
        .border_color(if active {
            tokens.tint(color, 0.42)
        } else {
            tokens.border_subtle
        })
        .text_color(if active { color } else { tokens.text_secondary })
        .whitespace_nowrap()
        .cursor_pointer()
        .when(!active, |el| el.hover(move |s| s.bg(hover_wash)))
        .child(label.into())
}
