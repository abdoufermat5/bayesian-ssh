//! Inventory Sources panel for configuring, syncing, and removing real
//! `bayesian_ssh::models::Source` entries inside the Fleet view.

use bayesian_ssh::models::SourceKind;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, icon_button, pill_chip, primary_cta_button, sculpted_card, section_eyebrow,
    tinted_button,
};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

const SUPPORTED_KINDS: [(SourceKind, &str, &str); 10] = [
    (SourceKind::SshConfig, "SSH Config", "path"),
    (SourceKind::Proxmox, "Proxmox", "host"),
    (SourceKind::Vmware, "VMware", "host"),
    (SourceKind::Kubernetes, "Kubernetes", "context"),
    (SourceKind::Docker, "Docker", "endpoint"),
    (SourceKind::Aws, "AWS", "region"),
    (SourceKind::Gcp, "GCP", "project"),
    (SourceKind::Tailscale, "Tailscale", "tailnet"),
    (SourceKind::Ansible, "Ansible", "path"),
    (SourceKind::Terraform, "Terraform", "path"),
];

pub(super) fn render_sources_panel(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let sources = ws.core.list_sources();
    let kind_idx = ws.source_kind_index.min(SUPPORTED_KINDS.len() - 1);
    let (selected_kind, _selected_label, config_key) = SUPPORTED_KINDS[kind_idx];
    let hover_wash = tokens.hover_wash();

    let mut kind_chips = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(5.0));
    for (idx, (_kind, label, _key)) in SUPPORTED_KINDS.into_iter().enumerate() {
        let active = idx == kind_idx;
        kind_chips = kind_chips.child(
            div()
                .id(("fleet-source-kind", idx))
                .px(px(8.0))
                .py(px(3.5))
                .rounded(px(6.0))
                .bg(if active {
                    tokens.tint(tokens.accent_sage, 0.16)
                } else {
                    tokens.tint(tokens.bg_base, 0.55)
                })
                .border_1()
                .border_color(if active {
                    tokens.tint(tokens.accent_sage, 0.44)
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
                    tokens.accent_sage
                } else {
                    tokens.text_secondary
                })
                .whitespace_nowrap()
                .cursor_pointer()
                .when(!active, |el| el.hover(move |s| s.bg(hover_wash)))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.source_kind_index = idx;
                    cx.notify();
                }))
                .child(label),
        );
    }

    let mut list_col = div()
        .id("fleet-sources-scroll")
        .flex()
        .flex_col()
        .max_h(px(176.0))
        .gap(px(6.0))
        .overflow_y_scroll();

    if sources.is_empty() {
        list_col = list_col.child(
            div()
                .px(px(12.0))
                .py(px(12.0))
                .rounded(px(8.0))
                .bg(tokens.tint(tokens.bg_base, 0.50))
                .border_1()
                .border_color(tokens.border_subtle)
                .text_size(px(11.5))
                .text_color(tokens.text_muted)
                .child("No inventory sources configured yet. Add one below to sync hosts."),
        );
    } else {
        for src in &sources {
            let src_id = src.id;
            let src_name = src.name.clone();
            let src_name_rm = src.name.clone();
            let id_key = src_id.as_u128() as usize;
            let kind_accent = source_kind_accent(src.kind, tokens);
            let sync_meta = if let Some(err) = &src.last_sync_error {
                (format!("Error: {err}"), tokens.status_err)
            } else if let Some(ts) = src.last_sync_at {
                (
                    format!("Synced {}", ts.format("%Y-%m-%d %H:%M UTC")),
                    tokens.text_muted,
                )
            } else {
                ("Never synced".to_string(), tokens.text_muted)
            };

            list_col = list_col.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(10.0))
                    .py(px(8.0))
                    .gap(px(10.0))
                    .rounded(px(8.0))
                    .bg(tokens.tint(tokens.bg_base, 0.52))
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(7.0))
                                    .child(pill_chip(
                                        source_kind_label(src.kind),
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
                                    ),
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
                            .gap(px(6.0))
                            .flex_shrink_0()
                            .child(
                                tinted_button(
                                    ("fleet-source-sync", id_key),
                                    "Sync",
                                    tokens.accent_sage,
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    move |this, _ev, _window, cx| {
                                        match this.core.sync_source(src_id) {
                                            Ok(summary) => {
                                                this.push_toast(format!(
                                                    "Synced '{src_name}': {summary}"
                                                ));
                                            }
                                            Err(err) => {
                                                this.push_toast(format!(
                                                    "Sync failed ({src_name}): {err}"
                                                ));
                                            }
                                        }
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
                                        match this.core.remove_source(src_id) {
                                            Ok(()) => {
                                                this.push_toast(format!(
                                                    "Removed source '{src_name_rm}'"
                                                ));
                                            }
                                            Err(err) => {
                                                this.push_toast(format!(
                                                    "Remove failed ({src_name_rm}): {err}"
                                                ));
                                            }
                                        }
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            );
        }
    }

    let add_form = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .pt(px(10.0))
        .border_t_1()
        .border_color(tokens.border_subtle)
        .child(section_eyebrow("ADD INVENTORY SOURCE", tokens))
        .child(kind_chips)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div().w(px(200.0)).flex_shrink_0().child(
                        render_text_field(
                            "fleet-source-name-input",
                            &ws.source_name_field,
                            ws.source_active_field == Some(0),
                            Some("server"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.source_active_field = Some(0);
                            this.fleet_search_focused = false;
                            this.batch_cmd_focused = false;
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
                )
                .child(
                    div().flex_1().min_w(px(200.0)).child(
                        render_text_field(
                            "fleet-source-config-input",
                            &ws.source_config_field,
                            ws.source_active_field == Some(1),
                            Some("globe"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.source_active_field = Some(1);
                            this.fleet_search_focused = false;
                            this.batch_cmd_focused = false;
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
                )
                .child(
                    primary_cta_button("fleet-source-add-btn", "Add Source", tokens).on_click(
                        cx.listener(move |this, _ev, _window, cx| {
                            let name = this.source_name_field.value.trim().to_string();
                            let raw_cfg = this.source_config_field.value.trim();
                            if name.is_empty() {
                                this.push_toast("Enter a name for the inventory source");
                                this.source_active_field = Some(0);
                                cx.notify();
                                return;
                            }
                            let config_json = build_source_config(raw_cfg, config_key);
                            match this
                                .core
                                .add_source(name.clone(), selected_kind, config_json)
                            {
                                Ok(_) => {
                                    this.source_name_field.clear();
                                    this.source_config_field.clear();
                                    this.source_active_field = None;
                                    this.push_toast(format!("Added inventory source '{name}'"));
                                }
                                Err(err) => {
                                    this.push_toast(format!(
                                        "Failed to add source '{name}': {err}"
                                    ));
                                }
                            }
                            cx.notify();
                        }),
                    ),
                ),
        );

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .p(px(14.0))
        .gap(px(10.0))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(icon("globe", 14.0, tokens.accent_sage))
                        .child(section_eyebrow("INVENTORY SOURCES", tokens))
                        .child(pill_chip(
                            format!("{} configured", sources.len()),
                            tokens.accent_sage,
                            tokens,
                        )),
                )
                .child(
                    icon_button("fleet-sources-close", "x", tokens.text_secondary, tokens)
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.fleet_sources_open = false;
                            this.source_active_field = None;
                            cx.notify();
                        })),
                ),
        )
        .child(list_col)
        .child(add_form)
        .into_any_element()
}

fn build_source_config(raw: &str, default_key: &'static str) -> serde_json::Value {
    if raw.is_empty() {
        return serde_json::json!({});
    }
    if raw.starts_with('{')
        && let Ok(parsed) = serde_json::from_str::<serde_json::Value>(raw)
    {
        return parsed;
    }
    let mut map = serde_json::Map::new();
    map.insert(
        default_key.to_string(),
        serde_json::Value::String(raw.to_string()),
    );
    serde_json::Value::Object(map)
}

fn source_kind_label(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::SshConfig => "SSH Config",
        SourceKind::Proxmox => "Proxmox",
        SourceKind::Vmware => "VMware",
        SourceKind::Kubernetes => "Kubernetes",
        SourceKind::Docker => "Docker",
        SourceKind::Aws => "AWS",
        SourceKind::Gcp => "GCP",
        SourceKind::Tailscale => "Tailscale",
        SourceKind::Ansible => "Ansible",
        SourceKind::Terraform => "Terraform",
        SourceKind::Azure => "Azure",
        SourceKind::Hetzner => "Hetzner",
        SourceKind::DigitalOcean => "DigitalOcean",
        SourceKind::Team => "Team",
    }
}

fn source_kind_accent(kind: SourceKind, tokens: &PaletteTokens) -> gpui::Rgba {
    match kind {
        SourceKind::Proxmox | SourceKind::Docker | SourceKind::Tailscale => tokens.accent_sage,
        SourceKind::Vmware | SourceKind::Kubernetes | SourceKind::Gcp | SourceKind::Azure => {
            tokens.accent_steel
        }
        SourceKind::Aws | SourceKind::Terraform | SourceKind::Ansible => tokens.ai_amber,
        _ => tokens.text_secondary,
    }
}
