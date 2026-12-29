//! Discovered LLM models filter, chip picker, and discovery error banner.

use gpui::{AnyElement, Context, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, pill_chip};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{PaletteTokens, icon};

pub(super) fn render_models_error_banner(models_err: &str, tokens: &PaletteTokens) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(7.0))
        .bg(tokens.tint(tokens.status_err, 0.10))
        .border_1()
        .border_color(tokens.tint(tokens.status_err, 0.28))
        .text_size(px(11.0))
        .text_color(tokens.status_err)
        .child(icon("alert", 13.0, tokens.status_err))
        .child(format!("Model discovery failed: {models_err}"))
        .into_any_element()
}

pub(super) fn render_models_picker(
    ws: &BsshWorkspace,
    available_models: &[String],
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let hover_wash = tokens.hover_wash();
    let total_models = available_models.len();
    let filter_lower = ws.llm_model_filter_field.value.trim().to_ascii_lowercase();
    let filtered_models: Vec<&String> = available_models
        .iter()
        .filter(|m| filter_lower.is_empty() || m.to_ascii_lowercase().contains(&filter_lower))
        .collect();
    let shown_count = filtered_models.len();
    let active_model = ws.llm_fields[1].value.trim().to_string();

    let mut model_chips = div().flex().flex_row().flex_wrap().gap(px(6.0)).w_full();
    for (idx, model_id) in filtered_models.into_iter().enumerate() {
        let is_sel = model_id == &active_model;
        let chosen = model_id.clone();
        model_chips = model_chips.child(
            div()
                .id(("settings-llm-model-chip", idx))
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(6.0))
                .bg(if is_sel {
                    tokens.tint(tokens.ai_amber, 0.18)
                } else {
                    tokens.tint(tokens.bg_base, 0.5)
                })
                .border_1()
                .border_color(if is_sel {
                    tokens.tint(tokens.ai_amber, 0.45)
                } else {
                    tokens.border_subtle
                })
                .text_size(px(10.5))
                .text_color(if is_sel {
                    tokens.ai_amber
                } else {
                    tokens.text_secondary
                })
                .cursor_pointer()
                .hover(move |s| if is_sel { s } else { s.bg(hover_wash) })
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.llm_fields[1].set_value(chosen.clone());
                    this.save_discovered_models_to_profile(false);
                    cx.notify();
                }))
                .child(model_id.clone()),
        );
    }

    let count_label = if filter_lower.is_empty() {
        format!("{total_models} models")
    } else {
        format!("{shown_count} / {total_models} models")
    };

    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .pt(px(2.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div().w(px(240.0)).child(
                        render_text_field(
                            "settings-llm-model-filter",
                            &ws.llm_model_filter_field,
                            ws.llm_model_filter_focused,
                            Some("search"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.llm_model_filter_focused = true;
                            this.llm_active_field = None;
                            this.timezone_custom_focused = false;
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(pill_chip(count_label, tokens.text_muted, tokens))
                        .child(
                            ghost_button(
                                "settings-llm-save-models",
                                "Save to profile",
                                tokens.ai_amber,
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, _window, cx| {
                                    this.save_discovered_models_to_profile(true);
                                    cx.notify();
                                },
                            )),
                        ),
                ),
        )
        .child(
            div()
                .id("settings-llm-models-scroll")
                .max_h(px(148.0))
                .overflow_y_scroll()
                .pr(px(4.0))
                .child(if shown_count == 0 {
                    div()
                        .py(px(6.0))
                        .text_size(px(11.0))
                        .text_color(tokens.text_muted)
                        .child("No models match filter")
                        .into_any_element()
                } else {
                    model_chips.into_any_element()
                }),
        )
        .into_any_element()
}
