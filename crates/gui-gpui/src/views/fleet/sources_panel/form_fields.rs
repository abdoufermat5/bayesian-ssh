//! Inventory source dynamic field grid, masked secret input, and test result banner.

use bayesian_ssh::services::inventory::discover::{
    ProviderFieldKind, ProviderFieldSpec, ProviderFormSpec, SourceTestResult,
};
use bssh_gui_core::events::ToastLevel;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::helpers::{current_bool_value, current_select_value, truncate_chars};
use super::{EDIT_SECRET_PLACEHOLDER, visible_source_field_keys};
use crate::app::BsshWorkspace;
use crate::components::badges::{status_dot, tinted_button};
use crate::components::text_input::{TextFieldState, render_text_field};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_field_grid(
    ws: &BsshWorkspace,
    spec: &ProviderFormSpec,
    fields: &[(usize, &ProviderFieldSpec)],
    is_editing: bool,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mut grid = div().flex().flex_col().gap(px(8.0));
    for pair in fields.chunks(2) {
        let mut row = div().flex().flex_row().items_start().gap(px(10.0)).w_full();
        for &(field_idx, field) in pair {
            row = row.child(div().flex_1().min_w_0().child(render_single_field(
                ws, spec, field_idx, field, is_editing, tokens, cx,
            )));
        }
        if pair.len() == 1 {
            row = row.child(div().flex_1().min_w_0());
        }
        grid = grid.child(row);
    }
    grid.into_any_element()
}

fn render_single_field(
    ws: &BsshWorkspace,
    spec: &ProviderFormSpec,
    field_idx: usize,
    field: &ProviderFieldSpec,
    is_editing: bool,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let label_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .child(
            div()
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tokens.text_secondary)
                .truncate()
                .child(field.label.clone()),
        )
        .when(field.required && !(is_editing && field.secret), |el| {
            el.child(
                div()
                    .text_size(px(10.5))
                    .text_color(tokens.ai_amber)
                    .child("*"),
            )
        });

    let widget: AnyElement = match &field.kind {
        ProviderFieldKind::Select(options) => {
            let active_val = current_select_value(ws, spec, &field.key)
                .unwrap_or_else(|| field.default_value.clone());
            let mut pills = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(4.0));
            for (opt_idx, opt) in options.iter().enumerate() {
                let selected = active_val == opt.value;
                let key_owned = field.key.clone();
                let val_owned = opt.value.clone();
                let hover_wash = tokens.hover_wash();
                pills = pills.child(
                    div()
                        .id(("fleet-source-opt", field_idx * 32 + opt_idx))
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(if selected {
                            tokens.tint(tokens.accent_sage, 0.16)
                        } else {
                            tokens.bg_base
                        })
                        .border_1()
                        .border_color(if selected {
                            tokens.tint(tokens.accent_sage, 0.44)
                        } else {
                            tokens.border_subtle
                        })
                        .text_size(px(10.5))
                        .font_weight(if selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if selected {
                            tokens.accent_sage
                        } else {
                            tokens.text_secondary
                        })
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .when(!selected, |el| el.hover(move |s| s.bg(hover_wash)))
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            this.source_form_selects
                                .insert(key_owned.clone(), val_owned.clone());
                            // Clear focus if an auth_group field was hidden by switching mode.
                            if key_owned == "auth_mode" {
                                let visible = visible_source_field_keys(this);
                                if let Some(cur) = &this.source_active_key
                                    && !visible.contains(cur)
                                {
                                    this.source_active_key = None;
                                }
                            }
                            cx.notify();
                        }))
                        .child(opt.label.clone()),
                );
            }
            pills.into_any_element()
        }
        ProviderFieldKind::Bool => {
            let enabled = current_bool_value(ws, field);
            let key_owned = field.key.clone();
            div()
                .id(("fleet-source-bool", field_idx))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .h(px(32.0))
                .px(px(10.0))
                .rounded(px(7.0))
                .bg(if enabled {
                    tokens.tint(tokens.accent_sage, 0.14)
                } else {
                    tokens.bg_base
                })
                .border_1()
                .border_color(if enabled {
                    tokens.tint(tokens.accent_sage, 0.42)
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.source_form_bools.insert(key_owned.clone(), !enabled);
                    cx.notify();
                }))
                .child(status_dot(
                    if enabled {
                        tokens.accent_sage
                    } else {
                        tokens.text_muted
                    },
                    6.0,
                ))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if enabled {
                            tokens.accent_sage
                        } else {
                            tokens.text_secondary
                        })
                        .child(if enabled { "On" } else { "Off" }),
                )
                .into_any_element()
        }
        ProviderFieldKind::Secret => {
            let focused = ws.source_active_key.as_deref() == Some(field.key.as_str());
            let placeholder = if is_editing {
                EDIT_SECRET_PLACEHOLDER.to_string()
            } else if !field.placeholder.is_empty() {
                field.placeholder.clone()
            } else {
                "Enter secret or env:VAR".to_string()
            };
            let state = ws
                .source_form_fields
                .get(&field.key)
                .cloned()
                .unwrap_or_else(|| TextFieldState::new(placeholder.clone()));
            let state_with_ph = TextFieldState {
                value: state.value,
                cursor: state.cursor,
                placeholder,
            };
            let key_owned = field.key.clone();
            let init_ph = state_with_ph.placeholder.clone();
            render_masked_text_field(
                ("fleet-source-field", field_idx),
                &state_with_ph,
                focused,
                Some("lock"),
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, window, cx| {
                this.source_form_fields
                    .entry(key_owned.clone())
                    .or_insert_with(|| TextFieldState::new(init_ph.clone()));
                this.source_active_key = Some(key_owned.clone());
                this.fleet_search_focused = false;
                this.batch_cmd_focused = false;
                this.bulk_bastion_active = None;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .into_any_element()
        }
        ProviderFieldKind::Text | ProviderFieldKind::Path | ProviderFieldKind::Number => {
            let focused = ws.source_active_key.as_deref() == Some(field.key.as_str());
            let placeholder = field.placeholder.clone();
            let default_val = field.default_value.clone();
            let state = ws
                .source_form_fields
                .get(&field.key)
                .cloned()
                .unwrap_or_else(|| {
                    if default_val.is_empty() {
                        TextFieldState::new(placeholder.clone())
                    } else {
                        TextFieldState::with_value(placeholder.clone(), default_val.clone())
                    }
                });
            let icon_name = match field.kind {
                ProviderFieldKind::Path => Some("folder"),
                ProviderFieldKind::Number => Some("sliders"),
                _ => None,
            };
            let key_owned = field.key.clone();
            let init_ph = placeholder;
            let init_val = default_val;
            render_text_field(
                ("fleet-source-field", field_idx),
                &state,
                focused,
                icon_name,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, window, cx| {
                this.source_form_fields
                    .entry(key_owned.clone())
                    .or_insert_with(|| {
                        if init_val.is_empty() {
                            TextFieldState::new(init_ph.clone())
                        } else {
                            TextFieldState::with_value(init_ph.clone(), init_val.clone())
                        }
                    });
                this.source_active_key = Some(key_owned.clone());
                this.fleet_search_focused = false;
                this.batch_cmd_focused = false;
                this.bulk_bastion_active = None;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .into_any_element()
        }
    };

    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .min_w_0()
        .child(label_row)
        .child(widget)
        .into_any_element()
}

pub(super) fn render_test_result_banner(
    res: &SourceTestResult,
    spec: &ProviderFormSpec,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let accent = if res.ok {
        tokens.status_ok
    } else if res.untrusted_cert_fingerprint.is_some() {
        tokens.ai_amber
    } else {
        tokens.status_err
    };

    let mut counts = Vec::new();
    if let Some(cluster) = &res.cluster_name {
        counts.push(format!("cluster: {cluster}"));
    }
    if res.node_count > 0 {
        counts.push(format!("{} node(s)", res.node_count));
    }
    if res.guest_count > 0 {
        counts.push(format!("{} guest(s)", res.guest_count));
    }
    if res.host_count > 0 && res.guest_count == 0 {
        counts.push(format!("{} host(s)", res.host_count));
    }

    let pin_fp = res
        .untrusted_cert_fingerprint
        .clone()
        .filter(|_| spec.supports_tls);

    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .px(px(10.0))
        .py(px(8.0))
        .rounded(px(8.0))
        .bg(tokens.tint(accent, 0.08))
        .border_1()
        .border_color(tokens.tint(accent, 0.36))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .flex_1()
                        .min_w_0()
                        .child(icon(if res.ok { "check" } else { "alert" }, 13.0, accent))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tokens.text_primary)
                                .truncate()
                                .child(truncate_chars(&res.summary, 140)),
                        ),
                )
                .when(!counts.is_empty(), |el| {
                    el.child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(10.0))
                            .text_color(accent)
                            .child(counts.join(" · ")),
                    )
                }),
        )
        .when_some(pin_fp, |el, fp| {
            let fp_btn = fp.clone();
            el.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(FONT_MONO)
                            .text_size(px(10.0))
                            .text_color(tokens.text_secondary)
                            .truncate()
                            .child(format!("SHA-256: {}", truncate_chars(&fp, 44))),
                    )
                    .child(
                        tinted_button(
                            "fleet-source-pin-cert-btn",
                            "Trust & Pin Fingerprint",
                            tokens.ai_amber,
                            tokens,
                        )
                        .flex_shrink_0()
                        .h(px(25.0))
                        .on_click(cx.listener(
                            move |this, _ev, _window, cx| {
                                this.source_form_selects
                                    .insert("tls_mode".to_string(), "pin".to_string());
                                this.source_form_fields.insert(
                                    "cert_fingerprint".to_string(),
                                    TextFieldState::with_value("SHA256:...", fp_btn.clone()),
                                );
                                this.push_toast_with_level(
                                    ToastLevel::Success,
                                    "Pinned TLS certificate fingerprint",
                                );
                                cx.notify();
                            },
                        )),
                    ),
            )
        })
        .into_any_element()
}

fn render_masked_text_field(
    id: impl Into<gpui::ElementId>,
    state: &TextFieldState,
    focused: bool,
    icon_name: Option<&'static str>,
    tokens: &PaletteTokens,
) -> gpui::Stateful<gpui::Div> {
    let char_count = state.value.chars().count();
    let masked = TextFieldState {
        value: "•".repeat(char_count),
        cursor: state.cursor.min(char_count),
        placeholder: state.placeholder.clone(),
    };
    render_text_field(id, &masked, focused, icon_name, tokens)
}
