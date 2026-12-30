//! Individual Fleet host card rendering.

use bssh_gui_core::app_core::FleetItem;
use gpui::{AnyElement, ClipboardItem, Context, FontWeight, Rgba, div, prelude::*, px};

use super::actions::format_copy_ssh_cmd;
use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, icon_button, pill_chip, pqc_badge, primary_cta_button, sculpted_card,
    source_badge, status_dot,
};
use crate::components::overlays::PendingConfirmAction;
use crate::components::tooltip::text_tooltip;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

fn power_status_info(status: Option<&str>, tokens: &PaletteTokens) -> (Option<Rgba>, bool) {
    let Some(raw) = status.map(str::trim).filter(|s| !s.is_empty()) else {
        return (None, false);
    };
    let lower = raw.to_ascii_lowercase();
    match lower.as_str() {
        "running" | "online" | "active" | "poweredon" | "powered_on" | "up" => {
            (Some(tokens.status_ok), false)
        }
        "paused" | "suspended" | "pending" | "starting" | "stopping" | "rebooting" => {
            (Some(tokens.ai_amber), false)
        }
        "stopped" | "offline" | "terminated" | "shutoff" | "poweredoff" | "powered_off"
        | "down" | "exited" => (Some(tokens.text_muted), true),
        _ => (Some(tokens.text_secondary), false),
    }
}

fn format_meta_micro_pill(item: &FleetItem) -> Option<String> {
    let meta = item.provider_meta.as_ref()?;
    let location = meta
        .node
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            meta.pool
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });
    let kind = meta
        .resource_kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let rid = meta
        .resource_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let resource = match (kind, rid) {
        (Some(k), Some(r)) if r.len() <= 10 => Some(format!("{k} {r}")),
        (Some(k), _) => Some(k.to_string()),
        (None, Some(r)) if r.len() <= 10 => Some(r.to_string()),
        _ => None,
    };

    match (location, resource) {
        (Some(loc), Some(res)) => Some(format!("{loc} · {res}")),
        (Some(loc), None) => Some(loc.to_string()),
        (None, Some(res)) => Some(res),
        (None, None) => None,
    }
}

pub(super) fn render_host_card(
    ws: &BsshWorkspace,
    item: &FleetItem,
    rank: usize,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let item_name = item.name.clone();
    let item_name_del = item.name.clone();
    let item_name_dup = item.name.clone();
    let ssh_cmd = format_copy_ssh_cmd(item);
    let item_id = item.id;
    let id_key = item_id.as_u128() as usize;
    let selected = ws.batch_selected_hosts.contains(&item_id);
    let has_vault_secret = ws.core.vault_status.stored_ids.contains(&item.id);
    let files_enabled = ws.core.settings.modules.files;
    let group_label = item
        .tags
        .first()
        .cloned()
        .unwrap_or_else(|| item.source_kind.clone());
    let (power_dot_color, is_stopped) = power_status_info(
        item.provider_meta
            .as_ref()
            .and_then(|m| m.status.as_deref()),
        tokens,
    );
    let is_dimmed = is_stopped || item.stale;
    let meta_pill = format_meta_micro_pill(item);
    let jump_via_hypervisor = item
        .provider_meta
        .as_ref()
        .is_some_and(|m| m.jump_via_hypervisor);
    let bastion_label = if jump_via_hypervisor {
        Some("via node".to_string())
    } else {
        item.bastion.as_deref().map(|b| format!("via {b}"))
    };
    let is_console_only = !item.has_ssh_host && item.console_uri.is_some();
    let show_secondary_console = item.has_ssh_host && item.console_uri.is_some();
    let primary_cta_label = if is_console_only {
        "Console"
    } else {
        "Connect"
    };
    let hover_wash = tokens.hover_wash();

    let mut card_meta_row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(5.0))
        .min_w_0()
        .child(pill_chip(group_label, tokens.accent_steel, tokens));

    if let Some(meta_text) = meta_pill {
        card_meta_row = card_meta_row.child(pill_chip(meta_text, tokens.text_secondary, tokens));
    }
    if let Some(route_label) = bastion_label {
        card_meta_row = card_meta_row.child(pill_chip(
            route_label,
            if jump_via_hypervisor {
                tokens.accent_sage
            } else {
                tokens.ai_amber
            },
            tokens,
        ));
    }
    if !item.local_overrides.is_empty() {
        card_meta_row = card_meta_row.child(pill_chip("edited", tokens.accent_steel, tokens));
    }
    if item.stale {
        card_meta_row = card_meta_row.child(pill_chip("stale", tokens.ai_amber, tokens));
    }

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .p(px(14.0))
        .gap(px(10.0))
        .border_color(if selected {
            tokens.accent_sage
        } else {
            tokens.border_subtle
        })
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
                        .flex_wrap()
                        .items_center()
                        .gap(px(5.0))
                        .min_w_0()
                        .child(icon(
                            "server",
                            13.0,
                            if item.online && !is_stopped {
                                tokens.accent_sage
                            } else {
                                tokens.text_muted
                            },
                        ))
                        .when_some(power_dot_color, |el, dot_color| {
                            el.child(status_dot(dot_color, 5.5))
                        })
                        .child(source_badge(&item.source_kind, tokens))
                        .child(pqc_badge(&item.pqc, tokens))
                        .child(
                            div()
                                .id(("fleet-rank", id_key))
                                .px(px(5.5))
                                .py(px(2.0))
                                .rounded(px(4.5))
                                .bg(tokens.tint(tokens.accent_sage, 0.10))
                                .border_1()
                                .border_color(tokens.tint(tokens.accent_sage, 0.28))
                                .font_family(FONT_MONO)
                                .text_size(px(9.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.accent_sage)
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_wash))
                                .tooltip(text_tooltip(
                                    "Click to explain Bayesian rank score",
                                    tokens,
                                ))
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
                                    let explanation = this.core.explain_host_rank(item_id);
                                    this.push_toast(explanation);
                                    cx.notify();
                                }))
                                .child(format!("#{rank}")),
                        )
                        .when(has_vault_secret, |el| {
                            el.child(
                                div()
                                    .id(("fleet-vault-lock", id_key))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(20.0))
                                    .h(px(20.0))
                                    .rounded(px(5.0))
                                    .bg(tokens.tint(tokens.accent_sage, 0.10))
                                    .border_1()
                                    .border_color(tokens.tint(tokens.accent_sage, 0.26))
                                    .tooltip(text_tooltip(
                                        "Stored credential in encrypted vault",
                                        tokens,
                                    ))
                                    .child(icon("lock", 10.5, tokens.accent_sage)),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(3.0))
                        .flex_shrink_0()
                        .when_some(item.latency_ms, |el, ms| {
                            el.child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.0))
                                    .text_color(tokens.text_muted)
                                    .pr(px(2.0))
                                    .child(format!("{ms} ms")),
                            )
                        })
                        .child(
                            icon_button(
                                ("fleet-copy-ssh", id_key),
                                "copy",
                                tokens.text_muted,
                                tokens,
                            )
                            .tooltip(text_tooltip("Copy SSH command", tokens))
                            .on_click(cx.listener(
                                move |this, _ev, _window, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        ssh_cmd.clone(),
                                    ));
                                    this.push_toast(format!("Copied: {ssh_cmd}"));
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            icon_button(
                                ("fleet-dup", id_key),
                                "columns",
                                tokens.text_muted,
                                tokens,
                            )
                            .tooltip(text_tooltip("Duplicate host", tokens))
                            .on_click(cx.listener(
                                move |this, _ev, _window, cx| {
                                    match this.core.duplicate_connection(item_id) {
                                        Ok(_) => this.push_toast(format!(
                                            "Duplicated connection '{item_name_dup}'"
                                        )),
                                        Err(err) => this.push_toast(format!(
                                            "Duplicate failed ({item_name_dup}): {err}"
                                        )),
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            icon_button(
                                ("fleet-edit", id_key),
                                "edit",
                                tokens.text_secondary,
                                tokens,
                            )
                            .tooltip(text_tooltip("Edit host", tokens))
                            .on_click(cx.listener(
                                move |this, _ev, _window, cx| {
                                    this.fleet_search_focused = false;
                                    this.open_edit_host_modal(item_id);
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            icon_button(
                                ("fleet-delete", id_key),
                                "trash",
                                tokens.status_err,
                                tokens,
                            )
                            .tooltip(text_tooltip("Delete host", tokens))
                            .on_click(cx.listener(
                                move |this, _ev, _window, cx| {
                                    this.request_confirm(PendingConfirmAction::DeleteHost {
                                        id: item_id,
                                        name: item_name_del.clone(),
                                    });
                                    cx.notify();
                                },
                            )),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .min_w_0()
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(13.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if is_dimmed {
                            tokens.text_secondary
                        } else {
                            tokens.text_primary
                        })
                        .truncate()
                        .child(item.name.clone()),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(tokens.text_secondary)
                        .truncate()
                        .child(item.host_uri.clone()),
                ),
        )
        .child(card_meta_row)
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(6.0))
                .when(files_enabled, |el| {
                    el.child(
                        ghost_button(
                            ("fleet-files", id_key),
                            "Files",
                            tokens.accent_steel,
                            tokens,
                        )
                        .on_click(cx.listener(
                            move |this, _ev, _window, cx| {
                                this.fleet_search_focused = false;
                                this.open_host_in_files(item_id);
                                cx.notify();
                            },
                        )),
                    )
                })
                .child(
                    ghost_button(
                        ("fleet-batch-toggle", id_key),
                        if selected { "In Batch" } else { "+ Batch" },
                        if selected {
                            tokens.accent_sage
                        } else {
                            tokens.text_secondary
                        },
                        tokens,
                    )
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        if let Some(pos) = this
                            .batch_selected_hosts
                            .iter()
                            .position(|id| *id == item_id)
                        {
                            this.batch_selected_hosts.remove(pos);
                        } else {
                            this.batch_selected_hosts.push(item_id);
                        }
                        cx.notify();
                    })),
                )
                .when(show_secondary_console, |el| {
                    el.child(
                        ghost_button(
                            ("fleet-console", id_key),
                            "Console",
                            tokens.accent_sage,
                            tokens,
                        )
                        .on_click(cx.listener(
                            move |this, _ev, window, cx| {
                                this.fleet_search_focused = false;
                                this.connect_host_console(item_id, cx);
                                window.focus(&this.focus_handle, cx);
                            },
                        )),
                    )
                })
                .child(
                    primary_cta_button(("fleet-connect", id_key), primary_cta_label, tokens)
                        .on_click(cx.listener(move |this, _ev, window, cx| {
                            this.fleet_search_focused = false;
                            match this.core.connect_fleet_item(item_id) {
                                Ok(_) => {
                                    window.focus(&this.focus_handle, cx);
                                    let msg = if is_console_only {
                                        format!("Opened console for {item_name}")
                                    } else {
                                        format!("Connected to {item_name}")
                                    };
                                    this.push_toast(msg);
                                }
                                Err(err) => {
                                    this.push_toast(format!("Connect failed ({item_name}): {err}"));
                                }
                            }
                            cx.notify();
                        })),
                ),
        )
        .into_any_element()
}
