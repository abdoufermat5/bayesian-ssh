//! 2-column host cards grid and honest empty states for the Fleet Inventory view.

use bssh_gui_core::app_core::FleetItem;
use gpui::{AnyElement, ClipboardItem, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, icon_button, pill_chip, pqc_badge, primary_cta_button, sculpted_card,
    source_badge,
};
use crate::components::overlays::PendingConfirmAction;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn matches_source_filter(item: &FleetItem, filter: &str) -> bool {
    let src = item.source_kind.to_ascii_lowercase();
    let uri = item.host_uri.to_ascii_lowercase();
    let f = filter.to_ascii_lowercase();
    match f.as_str() {
        "ssh" => src.contains("ssh") || src.contains("saved") || uri.starts_with("ssh://"),
        "pve" => src.contains("pve") || src.contains("proxmox") || uri.starts_with("pve://"),
        "vsphere" => {
            src.contains("vsphere") || src.contains("vmware") || uri.starts_with("vsphere://")
        }
        "k8s" => src.contains("k8s") || src.contains("kubernetes") || uri.starts_with("k8s://"),
        "docker" => src.contains("docker") || uri.starts_with("docker://"),
        "ssm" => src.contains("ssm") || src.contains("aws") || uri.starts_with("ssm://"),
        _ => src.contains(&f) || uri.contains(&f),
    }
}

pub(super) fn render_host_cards_area(
    ws: &BsshWorkspace,
    filtered: &[&FleetItem],
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    if ws.core.fleet.is_empty() {
        return render_empty_fleet(tokens, cx);
    }
    if filtered.is_empty() {
        return render_no_matches(tokens, cx);
    }

    let mut cards_list = div()
        .id("fleet-cards-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .gap(px(10.0))
        .overflow_y_scroll();

    for chunk in filtered.chunks(2) {
        let mut row = div().flex().flex_row().w_full().gap(px(10.0));
        for item in chunk {
            let rank = ws
                .core
                .fleet
                .iter()
                .position(|h| h.id == item.id)
                .map_or(1, |i| i + 1);
            row = row.child(render_host_card(ws, item, rank, tokens, cx));
        }
        if chunk.len() == 1 {
            row = row.child(div().flex_1());
        }
        cards_list = cards_list.child(row);
    }

    cards_list.into_any_element()
}

fn format_copy_ssh_cmd(item: &FleetItem) -> String {
    let target = item
        .host_uri
        .strip_prefix("ssh://")
        .unwrap_or(&item.host_uri);
    match target.rsplit_once(':') {
        Some((host, port)) if port.parse::<u16>().is_ok() && port != "22" => {
            format!("ssh -p {port} {host}")
        }
        Some((host, port)) if port.parse::<u16>().is_ok() => format!("ssh {host}"),
        _ => format!("ssh {target}"),
    }
}

fn render_host_card(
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
    let hover_wash = tokens.hover_wash();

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
                        .items_center()
                        .gap(px(5.0))
                        .min_w_0()
                        .child(icon(
                            "server",
                            13.0,
                            if item.online {
                                tokens.accent_sage
                            } else {
                                tokens.text_muted
                            },
                        ))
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
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(20.0))
                                    .h(px(20.0))
                                    .rounded(px(5.0))
                                    .bg(tokens.tint(tokens.accent_sage, 0.10))
                                    .border_1()
                                    .border_color(tokens.tint(tokens.accent_sage, 0.26))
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
                            icon_button(("fleet-dup", id_key), "plus", tokens.text_muted, tokens)
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
                                    match this.core.duplicate_connection(item_id) {
                                        Ok(_) => this.push_toast(format!(
                                            "Duplicated connection '{item_name_dup}'"
                                        )),
                                        Err(err) => this.push_toast(format!(
                                            "Duplicate failed ({item_name_dup}): {err}"
                                        )),
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            icon_button(
                                ("fleet-edit", id_key),
                                "edit",
                                tokens.text_secondary,
                                tokens,
                            )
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
                        .text_color(tokens.text_primary)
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
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(pill_chip(group_label, tokens.accent_steel, tokens))
                .child(
                    div()
                        .flex()
                        .items_center()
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
                            .on_click(cx.listener(
                                move |this, _ev, _window, cx| {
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
                                },
                            )),
                        )
                        .child(
                            primary_cta_button(("fleet-connect", id_key), "Connect", tokens)
                                .on_click(cx.listener(move |this, _ev, window, cx| {
                                    this.fleet_search_focused = false;
                                    match this.core.connect_fleet_item(item_id) {
                                        Ok(_) => {
                                            window.focus(&this.focus_handle, cx);
                                            this.push_toast(format!("Connected to {item_name}"));
                                        }
                                        Err(err) => {
                                            this.push_toast(format!(
                                                "Connect failed ({item_name}): {err}"
                                            ));
                                        }
                                    }
                                    cx.notify();
                                })),
                        ),
                ),
        )
        .into_any_element()
}

fn render_empty_fleet(tokens: &PaletteTokens, cx: &mut Context<BsshWorkspace>) -> AnyElement {
    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .p(px(32.0))
        .gap(px(14.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .w(px(48.0))
                .h(px(48.0))
                .rounded(px(14.0))
                .bg(tokens.tint(tokens.accent_sage, 0.12))
                .border_1()
                .border_color(tokens.tint(tokens.accent_sage, 0.30))
                .child(icon("server", 22.0, tokens.accent_sage)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child("No saved hosts yet"),
                )
                .child(
                    div()
                        .max_w(px(440.0))
                        .text_size(px(12.0))
                        .text_color(tokens.text_secondary)
                        .child(
                            "Add your first SSH server, jump bastion, or hypervisor target to connect with one click, track topology routes, and run PQC audits.",
                        ),
                ),
        )
        .child(
            primary_cta_button("fleet-add-first-btn", "+ Add First Connection", tokens).on_click(
                cx.listener(|this, _ev, _window, cx| {
                    this.fleet_search_focused = false;
                    this.open_add_host_modal();
                    cx.notify();
                }),
            ),
        )
        .into_any_element()
}

fn render_no_matches(tokens: &PaletteTokens, cx: &mut Context<BsshWorkspace>) -> AnyElement {
    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .p(px(28.0))
        .gap(px(12.0))
        .child(icon("search", 20.0, tokens.text_muted))
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tokens.text_primary)
                .child("No hosts match your current filter"),
        )
        .child(
            ghost_button(
                "fleet-clear-filters",
                "Clear Filters",
                tokens.text_secondary,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, _window, cx| {
                this.fleet_search_field.clear();
                this.fleet_source_filter = "All";
                this.fleet_tag_filter = None;
                this.fleet_pq_only = false;
                cx.notify();
            })),
        )
        .into_any_element()
}
