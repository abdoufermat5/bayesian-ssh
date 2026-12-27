//! Guided per-provider Inventory Sources panel with local auto-discovery,
//! async sync/test actions, inline remove confirmation, and secret-safe forms
//! driven directly by `bayesian_ssh::services::inventory::discover`.

use std::collections::HashMap;
use std::sync::OnceLock;

use bayesian_ssh::models::{Source, SourceKind};
use bayesian_ssh::services::inventory::discover::{
    DetectedSource, ProviderFieldKind, ProviderFieldSpec, ProviderFormSpec, SourceTestResult,
    all_provider_form_specs, build_config_from_fields, which_in_path,
};
use bssh_gui_core::app_core::SourceSummaryItem;
use bssh_gui_core::events::ToastLevel;
use gpui::{AnyElement, Context, FontWeight, Rgba, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, icon_button, pill_chip, primary_cta_button, sculpted_card, section_eyebrow,
    status_dot, tinted_button,
};
use crate::components::text_input::{TextFieldState, render_text_field};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

const NAME_FIELD_KEY: &str = "__name__";
const EDIT_SECRET_PLACEHOLDER: &str = "Leave blank to keep stored secret";

fn cached_provider_form_specs() -> &'static [ProviderFormSpec] {
    static SPECS: OnceLock<Vec<ProviderFormSpec>> = OnceLock::new();
    SPECS.get_or_init(all_provider_form_specs)
}

fn cached_spec_for_kind(kind: SourceKind) -> Option<&'static ProviderFormSpec> {
    cached_provider_form_specs().iter().find(|s| s.kind == kind)
}

/// Memoized `$PATH` availability check for render hot paths so painting never stats `$PATH`.
fn cached_which_in_path(bin: &str) -> bool {
    static CLI_CACHE: OnceLock<HashMap<String, bool>> = OnceLock::new();
    let map = CLI_CACHE.get_or_init(|| {
        let mut cache = HashMap::new();
        for spec in cached_provider_form_specs() {
            if let Some(cli) = &spec.requires_cli {
                cache
                    .entry(cli.clone())
                    .or_insert_with(|| which_in_path(cli));
            }
        }
        cache
    });
    map.get(bin).copied().unwrap_or(false)
}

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

fn render_discover_section(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let detected = &ws.core.detected_sources;

    let mut body = div().flex().flex_col().gap(px(6.0));
    if detected.is_empty() {
        body = body.child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(7.0))
                .bg(tokens.tint(tokens.bg_base, 0.45))
                .border_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(tokens.text_muted)
                        .child(
                            "Check ~/.ssh/config, kubeconfig, Docker/Podman sockets, Tailscale, Ansible, and Terraform (zero network calls).",
                        ),
                )
                .child(
                    tinted_button(
                        "fleet-discover-scan-now",
                        "Scan Local",
                        tokens.accent_sage,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.source_discover_open = true;
                        let found = this.core.discover_local_sources();
                        this.push_toast(format!("Found {} local candidate(s)", found.len()));
                        cx.notify();
                    })),
                ),
        );
    } else {
        for (idx, item) in detected.iter().enumerate() {
            let accent = source_kind_accent(item.kind, tokens);
            let spec_needs_cli =
                cached_spec_for_kind(item.kind).is_some_and(|s| s.requires_cli.is_some());
            let item_clone = item.clone();
            let item_cfg_clone = item.clone();

            let action: AnyElement = if item.already_configured {
                pill_chip("Added", tokens.status_ok, tokens).into_any_element()
            } else if !item.cli_available && spec_needs_cli {
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .flex_shrink_0()
                    .child(pill_chip("CLI missing", tokens.ai_amber, tokens))
                    .child(
                        ghost_button(
                            ("fleet-discover-configure", idx),
                            "Configure",
                            tokens.text_primary,
                            tokens,
                        )
                        .on_click(cx.listener(
                            move |this, _ev, _window, cx| {
                                populate_form_from_detected(this, &item_cfg_clone);
                                cx.notify();
                            },
                        )),
                    )
                    .into_any_element()
            } else {
                primary_cta_button(("fleet-discover-enable", idx), "Enable & Sync", tokens)
                    .h(px(26.0))
                    .px(px(10.0))
                    .text_size(px(11.0))
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        let name = item_clone.suggested_name.clone();
                        match this.core.add_source_with_secrets(
                            name.clone(),
                            item_clone.kind,
                            item_clone.config.clone(),
                            true,
                        ) {
                            Ok(_) => {
                                let _ = this.core.discover_local_sources();
                                this.push_toast_with_level(
                                    ToastLevel::Success,
                                    format!("Enabled '{name}' and started sync"),
                                );
                            }
                            Err(err) => {
                                this.push_toast_with_level(
                                    ToastLevel::Error,
                                    format!("Failed to enable '{name}': {err}"),
                                );
                            }
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            };

            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .bg(tokens.tint(tokens.bg_base, 0.50))
                    .border_1()
                    .border_color(tokens.tint(accent, 0.22))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(7.0))
                                    .min_w_0()
                                    .child(pill_chip(source_kind_short(item.kind), accent, tokens))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(tokens.text_primary)
                                            .truncate()
                                            .child(item.summary.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.0))
                                    .text_color(tokens.text_muted)
                                    .truncate()
                                    .child(item.detail.clone()),
                            ),
                    )
                    .child(action),
            );
        }
    }

    div()
        .flex()
        .flex_col()
        .gap(px(7.0))
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(tokens.tint(tokens.accent_sage, 0.04))
        .border_1()
        .border_color(tokens.tint(tokens.accent_sage, 0.18))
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
                        .gap(px(6.0))
                        .child(icon("sparkles", 12.0, tokens.accent_sage))
                        .child(section_eyebrow("LOCAL AUTO-DISCOVER", tokens))
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(tokens.text_muted)
                                .child("offline only"),
                        ),
                )
                .child(
                    ghost_button(
                        "fleet-discover-rescan-btn",
                        "Rescan",
                        tokens.text_secondary,
                        tokens,
                    )
                    .h(px(24.0))
                    .px(px(8.0))
                    .text_size(px(10.5))
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.source_discover_open = true;
                        let found = this.core.discover_local_sources();
                        this.push_toast(format!("Rescanned local sources: {} found", found.len()));
                        cx.notify();
                    })),
                ),
        )
        .child(body)
        .into_any_element()
}

fn render_sources_list(
    ws: &BsshWorkspace,
    summaries: &[SourceSummaryItem],
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mut list_col = div().flex().flex_col().gap(px(6.0));

    if summaries.is_empty() {
        list_col = list_col.child(
            div()
                .px(px(12.0))
                .py(px(10.0))
                .rounded(px(8.0))
                .bg(tokens.tint(tokens.bg_base, 0.48))
                .border_1()
                .border_color(tokens.border_subtle)
                .text_size(px(11.5))
                .text_color(tokens.text_muted)
                .child("No inventory sources configured yet. Enable a detected source above or add one below."),
        );
        return list_col.into_any_element();
    }

    for summary in summaries {
        let src = &summary.source;
        let src_id = src.id;
        let src_name = src.name.clone();
        let src_name_rm = src.name.clone();
        let src_for_edit = src.clone();
        let id_key = src_id.as_u128() as usize;
        let kind_accent = source_kind_accent(src.kind, tokens);
        let is_editing_row = ws.source_editing_id == Some(src_id);
        let is_syncing = summary.syncing;
        let pending_rm = ws
            .source_pending_remove
            .as_ref()
            .is_some_and(|(id, _)| *id == src_id);

        let host_label = if summary.host_count == 1 {
            "1 host".to_string()
        } else {
            format!("{} hosts", summary.host_count)
        };

        let sync_meta = if is_syncing {
            ("Syncing inventory…".to_string(), tokens.accent_sage)
        } else if let Some(err) = &src.last_sync_error {
            (
                format!("Error: {}", truncate_chars(err, 110)),
                tokens.status_err,
            )
        } else if let Some(ts) = src.last_sync_at {
            (
                format!("Synced {}", ts.format("%Y-%m-%d %H:%M UTC")),
                tokens.text_muted,
            )
        } else {
            ("Never synced".to_string(), tokens.text_muted)
        };

        let mut row = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(8.0))
            .bg(if is_editing_row {
                tokens.tint(tokens.accent_steel, 0.08)
            } else {
                tokens.tint(tokens.bg_base, 0.52)
            })
            .border_1()
            .border_color(if is_editing_row {
                tokens.tint(tokens.accent_steel, 0.42)
            } else if pending_rm {
                tokens.tint(tokens.status_err, 0.40)
            } else {
                tokens.border_subtle
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.0))
                                    .min_w_0()
                                    .child(pill_chip(
                                        source_kind_short(src.kind),
                                        kind_accent,
                                        tokens,
                                    ))
                                    .child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(tokens.text_primary)
                                            .truncate()
                                            .child(src.name.clone()),
                                    )
                                    .child(pill_chip(host_label, tokens.text_secondary, tokens))
                                    .when(summary.stale_count > 0, |el| {
                                        el.child(pill_chip(
                                            format!("{} stale", summary.stale_count),
                                            tokens.ai_amber,
                                            tokens,
                                        ))
                                    })
                                    .when(summary.refresh_interval_secs > 0, |el| {
                                        el.child(pill_chip(
                                            format_refresh_interval(summary.refresh_interval_secs),
                                            tokens.accent_steel,
                                            tokens,
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.0))
                                    .text_color(sync_meta.1)
                                    .truncate()
                                    .child(sync_meta.0),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(5.0))
                            .flex_shrink_0()
                            .child(
                                tinted_button(
                                    ("fleet-source-sync", id_key),
                                    if is_syncing { "Syncing…" } else { "Sync" },
                                    if is_syncing {
                                        tokens.text_muted
                                    } else {
                                        tokens.accent_sage
                                    },
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    move |this, _ev, _window, cx| {
                                        if is_syncing {
                                            return;
                                        }
                                        this.core.sync_source_async(src_id);
                                        this.push_toast(format!("Syncing '{src_name}'…"));
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                ghost_button(
                                    ("fleet-source-edit", id_key),
                                    "Edit",
                                    tokens.text_secondary,
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    move |this, _ev, _window, cx| {
                                        populate_form_from_source(this, &src_for_edit);
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                ghost_button(
                                    ("fleet-source-remove", id_key),
                                    "Remove",
                                    tokens.status_err,
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    move |this, _ev, _window, cx| {
                                        this.source_pending_remove =
                                            Some((src_id, src_name_rm.clone()));
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            );

        if pending_rm {
            let rm_label = src.name.clone();
            let rm_label_del = src.name.clone();
            row = row.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .pt(px(6.0))
                    .border_t_1()
                    .border_color(tokens.tint(tokens.status_err, 0.25))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .flex_1()
                            .min_w_0()
                            .child(icon("alert", 12.0, tokens.status_err))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(tokens.text_primary)
                                    .truncate()
                                    .child(format!("Remove '{}'?", src.name)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                ghost_button(
                                    ("fleet-source-rm-keep", id_key),
                                    "Keep hosts",
                                    tokens.text_primary,
                                    tokens,
                                )
                                .h(px(25.0))
                                .on_click(cx.listener(
                                    move |this, _ev, _window, cx| {
                                        match this.core.remove_source_with_options(src_id, false) {
                                            Ok(()) => {
                                                if this.source_editing_id == Some(src_id) {
                                                    reset_source_form(this);
                                                }
                                                this.source_pending_remove = None;
                                                if this.source_discover_open {
                                                    let _ = this.core.discover_local_sources();
                                                }
                                                this.push_toast(format!(
                                                    "Removed '{rm_label}' (hosts kept)"
                                                ));
                                            }
                                            Err(err) => {
                                                this.push_toast_with_level(
                                                    ToastLevel::Error,
                                                    format!("Remove failed: {err}"),
                                                );
                                            }
                                        }
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                tinted_button(
                                    ("fleet-source-rm-delete", id_key),
                                    "Remove + delete hosts",
                                    tokens.status_err,
                                    tokens,
                                )
                                .h(px(25.0))
                                .on_click(cx.listener(
                                    move |this, _ev, _window, cx| {
                                        match this.core.remove_source_with_options(src_id, true) {
                                            Ok(()) => {
                                                if this.source_editing_id == Some(src_id) {
                                                    reset_source_form(this);
                                                }
                                                this.source_pending_remove = None;
                                                if this.source_discover_open {
                                                    let _ = this.core.discover_local_sources();
                                                }
                                                this.push_toast(format!(
                                                    "Removed '{rm_label_del}' and its hosts"
                                                ));
                                            }
                                            Err(err) => {
                                                this.push_toast_with_level(
                                                    ToastLevel::Error,
                                                    format!("Remove failed: {err}"),
                                                );
                                            }
                                        }
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                ghost_button(
                                    ("fleet-source-rm-cancel", id_key),
                                    "Cancel",
                                    tokens.text_muted,
                                    tokens,
                                )
                                .h(px(25.0))
                                .on_click(cx.listener(
                                    |this, _ev, _window, cx| {
                                        this.source_pending_remove = None;
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            );
        }

        list_col = list_col.child(row);
    }

    list_col.into_any_element()
}

fn render_source_form(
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

fn render_field_grid(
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

fn render_test_result_banner(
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

fn current_spec(ws: &BsshWorkspace) -> &'static ProviderFormSpec {
    let specs = cached_provider_form_specs();
    let idx = ws.source_kind_index.min(specs.len().saturating_sub(1));
    &specs[idx]
}

fn seed_form_defaults(ws: &mut BsshWorkspace, spec: &ProviderFormSpec) {
    ws.source_form_fields.clear();
    ws.source_form_bools.clear();
    ws.source_form_selects.clear();
    ws.source_show_advanced = false;
    for field in &spec.fields {
        match &field.kind {
            ProviderFieldKind::Bool => {
                ws.source_form_bools
                    .insert(field.key.clone(), parse_bool_str(&field.default_value));
            }
            ProviderFieldKind::Select(_) => {
                if !field.default_value.is_empty() {
                    ws.source_form_selects
                        .insert(field.key.clone(), field.default_value.clone());
                }
            }
            ProviderFieldKind::Secret => {
                ws.source_form_fields
                    .insert(field.key.clone(), TextFieldState::new(&field.placeholder));
            }
            ProviderFieldKind::Text | ProviderFieldKind::Path | ProviderFieldKind::Number => {
                let state = if field.default_value.is_empty() {
                    TextFieldState::new(&field.placeholder)
                } else {
                    TextFieldState::with_value(&field.placeholder, &field.default_value)
                };
                ws.source_form_fields.insert(field.key.clone(), state);
            }
        }
    }
}

fn reset_source_form(ws: &mut BsshWorkspace) {
    let spec = current_spec(ws);
    ws.source_editing_id = None;
    ws.source_name_field.clear();
    ws.source_active_key = None;
    ws.source_testing = false;
    ws.core.last_source_test = None;
    seed_form_defaults(ws, spec);
}

fn populate_form_from_source(ws: &mut BsshWorkspace, source: &Source) {
    let specs = cached_provider_form_specs();
    if let Some((idx, spec)) = specs
        .iter()
        .enumerate()
        .find(|(_, s)| s.kind == source.kind)
    {
        ws.source_kind_index = idx;
        ws.source_editing_id = Some(source.id);
        ws.source_name_field.set_value(&source.name);
        populate_fields_from_json(ws, spec, &source.config, true);
    }
}

fn populate_form_from_detected(ws: &mut BsshWorkspace, detected: &DetectedSource) {
    let specs = cached_provider_form_specs();
    if let Some((idx, spec)) = specs
        .iter()
        .enumerate()
        .find(|(_, s)| s.kind == detected.kind)
    {
        ws.source_kind_index = idx;
        ws.source_editing_id = None;
        ws.source_name_field.set_value(&detected.suggested_name);
        populate_fields_from_json(ws, spec, &detected.config, false);
    }
}

fn populate_fields_from_json(
    ws: &mut BsshWorkspace,
    spec: &ProviderFormSpec,
    config: &serde_json::Value,
    blank_secrets: bool,
) {
    ws.source_form_fields.clear();
    ws.source_form_bools.clear();
    ws.source_form_selects.clear();
    ws.source_active_key = None;
    ws.source_pending_remove = None;
    ws.source_testing = false;
    ws.core.last_source_test = None;

    let mut has_nondefault_advanced = false;
    for field in &spec.fields {
        let raw_val = config.get(&field.key);
        match &field.kind {
            ProviderFieldKind::Secret => {
                let ph = if blank_secrets {
                    EDIT_SECRET_PLACEHOLDER
                } else {
                    &field.placeholder
                };
                ws.source_form_fields
                    .insert(field.key.clone(), TextFieldState::new(ph));
            }
            ProviderFieldKind::Bool => {
                let parsed = raw_val
                    .and_then(|v| v.as_bool().or_else(|| v.as_str().map(parse_bool_str)))
                    .unwrap_or_else(|| parse_bool_str(&field.default_value));
                if field.advanced && parsed != parse_bool_str(&field.default_value) {
                    has_nondefault_advanced = true;
                }
                ws.source_form_bools.insert(field.key.clone(), parsed);
            }
            ProviderFieldKind::Select(_) => {
                let val = raw_val
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| field.default_value.clone());
                if !val.is_empty() {
                    ws.source_form_selects.insert(field.key.clone(), val);
                }
            }
            ProviderFieldKind::Number => {
                let val = raw_val
                    .and_then(|v| {
                        v.as_u64()
                            .map(|n| n.to_string())
                            .or_else(|| v.as_i64().map(|n| n.to_string()))
                            .or_else(|| v.as_str().map(str::to_string))
                    })
                    .unwrap_or_else(|| field.default_value.clone());
                if field.advanced && !val.is_empty() && val != field.default_value {
                    has_nondefault_advanced = true;
                }
                let state = if val.is_empty() {
                    TextFieldState::new(&field.placeholder)
                } else {
                    TextFieldState::with_value(&field.placeholder, val)
                };
                ws.source_form_fields.insert(field.key.clone(), state);
            }
            ProviderFieldKind::Text | ProviderFieldKind::Path => {
                let val = raw_val
                    .map(|v| match v {
                        serde_json::Value::String(s) => s.clone(),
                        serde_json::Value::Array(arr) => arr
                            .iter()
                            .filter_map(serde_json::Value::as_str)
                            .collect::<Vec<_>>()
                            .join(", "),
                        other => other.to_string(),
                    })
                    .unwrap_or_else(|| field.default_value.clone());
                if field.advanced && !val.is_empty() && val != field.default_value {
                    has_nondefault_advanced = true;
                }
                let state = if val.is_empty() {
                    TextFieldState::new(&field.placeholder)
                } else {
                    TextFieldState::with_value(&field.placeholder, val)
                };
                ws.source_form_fields.insert(field.key.clone(), state);
            }
        }
    }
    ws.source_show_advanced = has_nondefault_advanced;
}

fn collect_field_values(ws: &BsshWorkspace, spec: &ProviderFormSpec) -> HashMap<String, String> {
    let mut values = HashMap::new();
    for field in &spec.fields {
        match &field.kind {
            ProviderFieldKind::Bool => {
                let b = current_bool_value(ws, field);
                values.insert(
                    field.key.clone(),
                    if b { "true" } else { "false" }.to_string(),
                );
            }
            ProviderFieldKind::Select(_) => {
                if let Some(val) = current_select_value(ws, spec, &field.key) {
                    values.insert(field.key.clone(), val);
                }
            }
            ProviderFieldKind::Secret => {
                if let Some(state) = ws.source_form_fields.get(&field.key)
                    && !state.value.is_empty()
                {
                    values.insert(field.key.clone(), state.value.clone());
                }
            }
            ProviderFieldKind::Text | ProviderFieldKind::Path | ProviderFieldKind::Number => {
                let val = ws
                    .source_form_fields
                    .get(&field.key)
                    .map(|s| s.value.clone())
                    .unwrap_or_else(|| field.default_value.clone());
                values.insert(field.key.clone(), val);
            }
        }
    }
    values
}

fn is_field_visible(
    ws: &BsshWorkspace,
    spec: &ProviderFormSpec,
    field: &ProviderFieldSpec,
) -> bool {
    if let Some(group) = field.auth_group.as_deref() {
        let auth_mode = current_select_value(ws, spec, "auth_mode");
        if auth_mode.as_deref() != Some(group) {
            return false;
        }
    }
    if !field.advanced || is_promoted_tls_field(ws, spec, field) {
        return true;
    }
    ws.source_show_advanced
}

fn is_promoted_tls_field(
    ws: &BsshWorkspace,
    spec: &ProviderFormSpec,
    field: &ProviderFieldSpec,
) -> bool {
    let tls_mode = current_select_value(ws, spec, "tls_mode");
    (field.key == "cert_fingerprint" && tls_mode.as_deref() == Some("pin"))
        || (field.key == "ca_cert" && tls_mode.as_deref() == Some("custom_ca"))
}

fn current_select_value(ws: &BsshWorkspace, spec: &ProviderFormSpec, key: &str) -> Option<String> {
    ws.source_form_selects
        .get(key)
        .filter(|s| !s.is_empty())
        .cloned()
        .or_else(|| {
            spec.fields
                .iter()
                .find(|f| f.key == key)
                .map(|f| f.default_value.clone())
                .filter(|s| !s.is_empty())
        })
}

fn current_bool_value(ws: &BsshWorkspace, field: &ProviderFieldSpec) -> bool {
    ws.source_form_bools
        .get(&field.key)
        .copied()
        .unwrap_or_else(|| parse_bool_str(&field.default_value))
}

fn is_editable_text_field(kind: &ProviderFieldKind) -> bool {
    matches!(
        kind,
        ProviderFieldKind::Text
            | ProviderFieldKind::Path
            | ProviderFieldKind::Number
            | ProviderFieldKind::Secret
    )
}

fn parse_bool_str(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "true" | "1" | "yes" | "on"
    )
}

fn format_refresh_interval(secs: u64) -> String {
    if secs >= 3600 && secs.is_multiple_of(3600) {
        format!("{}h", secs / 3600)
    } else if secs >= 60 && secs.is_multiple_of(60) {
        format!("{}m", secs / 60)
    } else {
        format!("{secs}s")
    }
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn source_kind_label(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Proxmox => "Proxmox",
        SourceKind::Vmware => "VMware",
        SourceKind::Hetzner => "Hetzner",
        SourceKind::DigitalOcean => "DigitalOcean",
        SourceKind::Aws => "AWS",
        SourceKind::Gcp => "GCP",
        SourceKind::Azure => "Azure",
        SourceKind::Kubernetes => "Kubernetes",
        SourceKind::Docker => "Docker",
        SourceKind::Tailscale => "Tailscale",
        SourceKind::SshConfig => "SSH Config",
        SourceKind::Ansible => "Ansible",
        SourceKind::Terraform => "Terraform",
        SourceKind::Team => "Team",
    }
}

fn source_kind_short(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Proxmox => "PVE",
        SourceKind::Vmware => "ESXi",
        SourceKind::Hetzner => "HC",
        SourceKind::DigitalOcean => "DO",
        SourceKind::Aws => "AWS",
        SourceKind::Gcp => "GCP",
        SourceKind::Azure => "AZ",
        SourceKind::Kubernetes => "K8s",
        SourceKind::Docker => "DKR",
        SourceKind::Tailscale => "TS",
        SourceKind::SshConfig => "SSH",
        SourceKind::Ansible => "ANS",
        SourceKind::Terraform => "TF",
        SourceKind::Team => "TEAM",
    }
}

fn source_kind_accent(kind: SourceKind, tokens: &PaletteTokens) -> Rgba {
    match kind {
        SourceKind::Proxmox | SourceKind::Docker | SourceKind::Tailscale => tokens.accent_sage,
        SourceKind::Vmware | SourceKind::Kubernetes | SourceKind::Gcp | SourceKind::Azure => {
            tokens.accent_steel
        }
        SourceKind::Aws | SourceKind::Terraform | SourceKind::Ansible => tokens.ai_amber,
        SourceKind::Hetzner | SourceKind::DigitalOcean => tokens.status_ok,
        SourceKind::SshConfig | SourceKind::Team => tokens.text_secondary,
    }
}
