//! Add/edit inventory source form shell, kind selector, and action buttons.

use bayesian_ssh::services::inventory::discover::{ProviderFormSpec, build_config_from_fields};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::form_fields::{render_field_grid, render_test_result_banner};
use super::helpers::{
    cached_which_in_path, collect_field_values, is_field_visible, is_promoted_tls_field,
    reset_source_form, seed_form_defaults, source_kind_accent, source_kind_label,
};
use super::{NAME_FIELD_KEY, submit_source_form};
use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, primary_cta_button, section_eyebrow, tinted_button,
};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_source_form(
    ws: &BsshWorkspace,
    specs: &[ProviderFormSpec],
    kind_idx: usize,
    spec: &ProviderFormSpec,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let is_editing = ws.source_editing_id.is_some();
    let is_testing = ws.source_testing && ws.core.last_source_test.is_none();
    let hover_wash = tokens.hover_wash();

    let mut kind_chips = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(5.0));
    for (idx, item) in specs.iter().enumerate() {
        let active = idx == kind_idx;
        let accent = source_kind_accent(item.kind, tokens);
        let next_spec = item.clone();
        kind_chips = kind_chips.child(
            div()
                .id(("fleet-source-kind", idx))
                .px(px(8.0))
                .py(px(3.5))
                .rounded(px(6.0))
                .bg(if active {
                    tokens.tint(accent, 0.16)
                } else {
                    tokens.tint(tokens.bg_base, 0.55)
                })
                .border_1()
                .border_color(if active {
                    tokens.tint(accent, 0.44)
                } else {
                    tokens.border_subtle
                })
                .font_family(FONT_MONO)
                .text_size(px(10.0))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if active {
                    accent
                } else {
                    tokens.text_secondary
                })
                .whitespace_nowrap()
                .cursor_pointer()
                .when(!active, |el| el.hover(move |s| s.bg(hover_wash)))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.source_kind_index = idx;
                    this.source_editing_id = None;
                    this.source_active_key = None;
                    this.source_testing = false;
                    this.core.last_source_test = None;
                    seed_form_defaults(this, &next_spec);
                    cx.notify();
                }))
                .child(source_kind_label(item.kind)),
        );
    }

    let missing_cli = spec
        .requires_cli
        .as_deref()
        .filter(|bin| !cached_which_in_path(bin));

    let mut primary_fields = Vec::new();
    let mut advanced_fields = Vec::new();
    for (idx, field) in spec.fields.iter().enumerate() {
        if !is_field_visible(ws, spec, field) {
            continue;
        }
        if !field.advanced || is_promoted_tls_field(ws, spec, field) {
            primary_fields.push((idx, field));
        } else {
            advanced_fields.push((idx, field));
        }
    }
    let total_advanced_count = spec
        .fields
        .iter()
        .filter(|f| f.advanced && !is_promoted_tls_field(ws, spec, f))
        .count();

    let name_focused = ws.source_active_key.as_deref() == Some(NAME_FIELD_KEY);
    let name_block = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .w_full()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_secondary)
                        .child("Source Name"),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.ai_amber)
                        .child("*"),
                ),
        )
        .child(
            render_text_field(
                "fleet-source-name-input",
                &ws.source_name_field,
                name_focused,
                Some("server"),
                tokens,
            )
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.source_active_key = Some(NAME_FIELD_KEY.to_string());
                this.fleet_search_focused = false;
                this.batch_cmd_focused = false;
                this.bulk_bastion_active = None;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        );

    let test_banner = ws
        .core
        .last_source_test
        .as_ref()
        .map(|res| render_test_result_banner(res, spec, tokens, cx));

    let spec_for_test = spec.clone();

    div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .pt(px(10.0))
        .border_t_1()
        .border_color(tokens.border_subtle)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(section_eyebrow(
                    if is_editing {
                        "EDIT INVENTORY SOURCE"
                    } else {
                        "ADD INVENTORY SOURCE"
                    },
                    tokens,
                ))
                .when(is_editing, |el| {
                    el.child(pill_chip("Editing", tokens.accent_steel, tokens))
                }),
        )
        .child(kind_chips)
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(tokens.text_muted)
                        .child(spec.description.clone()),
                )
                .when_some(missing_cli, |el, bin| {
                    el.child(pill_chip(
                        format!("Requires `{bin}` in PATH"),
                        tokens.ai_amber,
                        tokens,
                    ))
                }),
        )
        .child(name_block)
        .child(render_field_grid(
            ws,
            spec,
            &primary_fields,
            is_editing,
            tokens,
            cx,
        ))
        .when(total_advanced_count > 0, |el| {
            let expanded = ws.source_show_advanced;
            el.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("fleet-source-advanced-toggle")
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(5.0))
                            .px(px(6.0))
                            .py(px(3.0))
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(tokens.text_secondary)
                            .hover(move |s| s.bg(hover_wash))
                            .on_click(cx.listener(|this, _ev, _window, cx| {
                                this.source_show_advanced = !this.source_show_advanced;
                                cx.notify();
                            }))
                            .child(icon(
                                if expanded {
                                    "chevron-up"
                                } else {
                                    "chevron-down"
                                },
                                13.0,
                                tokens.text_muted,
                            ))
                            .child(format!("Advanced & Routing ({total_advanced_count})")),
                    )
                    .when(expanded, |inner| {
                        inner.child(render_field_grid(
                            ws,
                            spec,
                            &advanced_fields,
                            is_editing,
                            tokens,
                            cx,
                        ))
                    }),
            )
        })
        .when_some(test_banner, |el, banner| el.child(banner))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .pt(px(4.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            tinted_button(
                                "fleet-source-test-btn",
                                if is_testing {
                                    "Testing…"
                                } else {
                                    "Test Connection"
                                },
                                if is_testing {
                                    tokens.ai_amber
                                } else {
                                    tokens.accent_steel
                                },
                                tokens,
                            )
                            .on_click(cx.listener(
                                move |this, _ev, _window, cx| {
                                    if this.source_testing && this.core.last_source_test.is_none() {
                                        return;
                                    }
                                    let values = collect_field_values(this, &spec_for_test);
                                    let cfg = build_config_from_fields(spec_for_test.kind, &values);
                                    let name = this.source_name_field.value.trim().to_string();
                                    let display = if name.is_empty() {
                                        spec_for_test.display_name.clone()
                                    } else {
                                        name
                                    };
                                    this.source_testing = true;
                                    this.core.test_source_async(
                                        spec_for_test.kind,
                                        display,
                                        cfg,
                                        this.source_editing_id,
                                    );
                                    cx.notify();
                                },
                            )),
                        )
                        .when(is_editing, |el| {
                            el.child(
                                ghost_button(
                                    "fleet-source-cancel-edit-btn",
                                    "Cancel Edit",
                                    tokens.text_secondary,
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    |this, _ev, _window, cx| {
                                        reset_source_form(this);
                                        cx.notify();
                                    },
                                )),
                            )
                        }),
                )
                .child(
                    primary_cta_button(
                        "fleet-source-submit-btn",
                        if is_editing {
                            "Save & Sync"
                        } else {
                            "Add & Sync"
                        },
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        submit_source_form(this);
                        cx.notify();
                    })),
                ),
        )
        .into_any_element()
}
