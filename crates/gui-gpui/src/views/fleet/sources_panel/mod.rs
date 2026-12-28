//! Guided per-provider Inventory Sources panel with local auto-discovery,
//! async sync/test actions, inline remove confirmation, and secret-safe forms
//! driven directly by `bayesian_ssh::services::inventory::discover`.

mod discover;
mod form;
mod form_fields;
mod helpers;
mod list;

use bayesian_ssh::models::SourceKind;
use bayesian_ssh::services::inventory::discover::{build_config_from_fields, which_in_path};
use bssh_gui_core::app_core::SourceSummaryItem;
use bssh_gui_core::events::ToastLevel;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use self::discover::render_discover_section;
use self::form::render_source_form;
use self::helpers::{
    cached_provider_form_specs, collect_field_values, current_spec, is_editable_text_field,
    is_field_visible, is_promoted_tls_field, reset_source_form,
};
use self::list::render_sources_list;
use crate::app::BsshWorkspace;
use crate::components::badges::{
    icon_button, pill_chip, sculpted_card, section_eyebrow, tinted_button,
};
use crate::theme_bridge::{PaletteTokens, icon};

pub(super) const NAME_FIELD_KEY: &str = "__name__";
pub(super) const EDIT_SECRET_PLACEHOLDER: &str = "Leave blank to keep stored secret";

/// Returns editable field keys currently visible in the add/edit source form,
/// in visual Tab order (`"__name__"` first, then primary, then advanced).
pub(crate) fn visible_source_field_keys(ws: &BsshWorkspace) -> Vec<String> {
    let spec = current_spec(ws);
    let mut keys = vec![NAME_FIELD_KEY.to_string()];

    for field in &spec.fields {
        if is_editable_text_field(&field.kind)
            && is_field_visible(ws, spec, field)
            && (!field.advanced || is_promoted_tls_field(ws, spec, field))
        {
            keys.push(field.key.clone());
        }
    }
    if ws.source_show_advanced {
        for field in &spec.fields {
            if is_editable_text_field(&field.kind)
                && is_field_visible(ws, spec, field)
                && field.advanced
                && !is_promoted_tls_field(ws, spec, field)
            {
                keys.push(field.key.clone());
            }
        }
    }
    keys
}

/// Validates and submits the currently open add/edit inventory source form.
pub(crate) fn submit_source_form(ws: &mut BsshWorkspace) {
    let spec = current_spec(ws);
    let name = ws.source_name_field.value.trim().to_string();
    if name.is_empty() {
        ws.push_toast_with_level(ToastLevel::Warning, "Enter a name for the inventory source");
        ws.source_active_key = Some(NAME_FIELD_KEY.to_string());
        return;
    }

    let values = collect_field_values(ws, spec);
    let is_editing = ws.source_editing_id.is_some();
    let cli_available = spec.requires_cli.as_deref().is_some_and(which_in_path);

    for field in &spec.fields {
        if !field.required || !is_field_visible(ws, spec, field) {
            continue;
        }
        // Editing leaves stored secrets blank to preserve the existing sentinel.
        if is_editing && field.secret {
            continue;
        }
        // Hetzner / DigitalOcean allow blank token when their CLI is installed.
        if field.secret
            && field.key == "api_token"
            && cli_available
            && matches!(spec.kind, SourceKind::Hetzner | SourceKind::DigitalOcean)
        {
            continue;
        }
        let val = values.get(&field.key).map(String::as_str).unwrap_or("");
        if val.trim().is_empty() {
            ws.push_toast_with_level(
                ToastLevel::Warning,
                format!("{} is required for {}", field.label, spec.display_name),
            );
            if field.advanced && !ws.source_show_advanced {
                ws.source_show_advanced = true;
            }
            if is_editable_text_field(&field.kind) {
                ws.source_active_key = Some(field.key.clone());
            }
            return;
        }
    }

    let config_json = build_config_from_fields(spec.kind, &values);
    let result = if let Some(edit_id) = ws.source_editing_id {
        ws.core
            .update_source_with_secrets(edit_id, name.clone(), config_json, true)
            .map(|_| format!("Updated '{name}' and started sync"))
    } else {
        ws.core
            .add_source_with_secrets(name.clone(), spec.kind, config_json, true)
            .map(|_| format!("Added '{name}' and started sync"))
    };

    match result {
        Ok(msg) => {
            reset_source_form(ws);
            if ws.source_discover_open {
                let _ = ws.core.discover_local_sources();
            }
            ws.push_toast_with_level(ToastLevel::Success, msg);
        }
        Err(err) => {
            ws.push_toast_with_level(
                ToastLevel::Error,
                format!("Failed to save source '{name}': {err}"),
            );
        }
    }
}

/// Renders the complete Inventory Sources panel inside the Fleet view.
pub(super) fn render_sources_panel(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let specs = cached_provider_form_specs();
    let kind_idx = ws.source_kind_index.min(specs.len().saturating_sub(1));
    let spec = &specs[kind_idx];
    let summaries = &ws.core.source_summaries;
    let show_discover = ws.source_discover_open || summaries.is_empty();

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_shrink_0()
        .child(render_header(ws, summaries, tokens, cx))
        .child(
            div()
                .id("fleet-sources-panel-scroll")
                .flex()
                .flex_col()
                .max_h(px(360.0))
                .px(px(14.0))
                .pb(px(14.0))
                .gap(px(12.0))
                .overflow_y_scroll()
                .when(show_discover, |el| {
                    el.child(render_discover_section(ws, tokens, cx))
                })
                .child(render_sources_list(ws, summaries, tokens, cx))
                .child(render_source_form(ws, specs, kind_idx, spec, tokens, cx)),
        )
        .into_any_element()
}

fn render_header(
    ws: &BsshWorkspace,
    summaries: &[SourceSummaryItem],
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let any_syncing = !ws.core.source_syncing.is_empty();
    let discover_open = ws.source_discover_open;
    let discover_accent = if discover_open {
        tokens.accent_sage
    } else {
        tokens.text_secondary
    };

    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .px(px(14.0))
        .pt(px(12.0))
        .pb(px(10.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(icon("globe", 14.0, tokens.accent_sage))
                .child(section_eyebrow("INVENTORY SOURCES", tokens))
                .child(pill_chip(
                    format!("{} configured", summaries.len()),
                    tokens.accent_sage,
                    tokens,
                )),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .flex_shrink_0()
                .child(
                    div()
                        .id("fleet-sources-discover-btn")
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(5.0))
                        .h(px(28.0))
                        .px(px(10.5))
                        .rounded(px(6.0))
                        .bg(tokens.tint(discover_accent, 0.12))
                        .border_1()
                        .border_color(tokens.tint(discover_accent, 0.34))
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(discover_accent)
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .hover({
                            let hover_bg = tokens.tint(discover_accent, 0.20);
                            let hover_border = tokens.tint(discover_accent, 0.48);
                            move |s| s.bg(hover_bg).border_color(hover_border)
                        })
                        .child(icon("search", 12.0, discover_accent))
                        .child(if discover_open {
                            "Hide Discovery"
                        } else {
                            "Discover Local"
                        })
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.source_discover_open = !this.source_discover_open;
                            if this.source_discover_open {
                                let found = this.core.discover_local_sources();
                                this.push_toast(format!(
                                    "Scanned local configs: {} candidate(s) found",
                                    found.len()
                                ));
                            }
                            cx.notify();
                        })),
                )
                .child(
                    tinted_button(
                        "fleet-sources-sync-all-btn",
                        if any_syncing {
                            "Syncing…"
                        } else {
                            "Sync All"
                        },
                        if any_syncing {
                            tokens.ai_amber
                        } else {
                            tokens.accent_steel
                        },
                        tokens,
                    )
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        if this.core.source_summaries.is_empty() {
                            this.push_toast("No inventory sources configured to sync");
                        } else if !this.core.source_syncing.is_empty() {
                            this.push_toast("Background sync already in progress");
                        } else {
                            this.core.sync_all_sources_async();
                            this.push_toast("Started background sync for all sources");
                        }
                        cx.notify();
                    })),
                )
                .child(
                    icon_button("fleet-sources-close", "x", tokens.text_secondary, tokens)
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.fleet_sources_open = false;
                            this.source_active_key = None;
                            this.source_pending_remove = None;
                            cx.notify();
                        })),
                ),
        )
        .into_any_element()
}
