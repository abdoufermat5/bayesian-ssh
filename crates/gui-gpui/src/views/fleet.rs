//! Fleet Inventory view (`WorkspaceMode::Fleet`).
//!
//! 100% real data from `ws.core.fleet`:
//! - Search bar (`render_text_field`), source filter chips, `PQ Only` toggle,
//!   DB `Refresh` icon button, and `+ New Host` primary CTA
//! - Clean 2-column host cards with 1-click `Connect`, `+ Batch`, and `Delete`
//! - Honest empty states when no hosts exist or no hosts match filters
//! - Contextual Parallel Batch Exec panel shown only when hosts are selected

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, icon_button, pill_chip, pqc_badge, primary_cta_button, sculpted_card,
    section_eyebrow, source_badge, status_dot,
};
use crate::components::resize_handle::{ResizeTarget, col_resize_handle};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

const SOURCE_FILTERS: [&str; 7] = ["All", "SSH", "PVE", "vSphere", "K8s", "Docker", "SSM"];

/// Renders the Fleet Inventory stage and contextual Parallel Batch Exec panel.
pub fn render_fleet(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_filter = ws.fleet_source_filter;
    let pq_only = ws.fleet_pq_only;
    let search_query = ws.fleet_search_field.value.trim().to_ascii_lowercase();

    let filtered: Vec<_> = ws
        .core
        .fleet
        .iter()
        .filter(|item| {
            if pq_only && !item.pqc.is_pq() {
                return false;
            }
            if active_filter != "All" && !matches_source_filter(item, active_filter) {
                return false;
            }
            if search_query.is_empty() {
                return true;
            }
            item.name.to_ascii_lowercase().contains(&search_query)
                || item.host_uri.to_ascii_lowercase().contains(&search_query)
                || item
                    .source_kind
                    .to_ascii_lowercase()
                    .contains(&search_query)
                || item
                    .tags
                    .iter()
                    .any(|t| t.to_ascii_lowercase().contains(&search_query))
        })
        .collect();

    // Source filter chips
    let mut filter_chips = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .flex_wrap();
    for (idx, src) in SOURCE_FILTERS.into_iter().enumerate() {
        let active = active_filter == src;
        let hover_wash = tokens.hover_wash();
        filter_chips = filter_chips.child(
            div()
                .id(("fleet-src-filter", idx))
                .px(px(9.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .bg(if active {
                    tokens.cta_bg
                } else {
                    tokens.tint(tokens.text_primary, 0.04)
                })
                .border_1()
                .border_color(if active {
                    tokens.cta_bg
                } else {
                    tokens.border_subtle
                })
                .text_size(px(11.0))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if active {
                    tokens.cta_fg
                } else {
                    tokens.text_secondary
                })
                .cursor_pointer()
                .when(!active, |el| el.hover(move |s| s.bg(hover_wash)))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.fleet_source_filter = src;
                    cx.notify();
                }))
                .child(src),
        );
    }

    // Top search + filter + action toolbar
    let toolbar = sculpted_card(tokens)
        .flex()
        .flex_col()
        .px(px(14.0))
        .py(px(11.0))
        .gap(px(10.0))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div().flex_1().min_w(px(200.0)).max_w(px(420.0)).child(
                        render_text_field(
                            "fleet-search-input",
                            &ws.fleet_search_field,
                            ws.fleet_search_focused,
                            Some("search"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.fleet_search_focused = true;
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
                        .gap(px(7.0))
                        .flex_shrink_0()
                        .child(pill_chip(
                            format!("{} / {} hosts", filtered.len(), ws.core.fleet.len()),
                            tokens.text_secondary,
                            tokens,
                        ))
                        .child(
                            icon_button(
                                "fleet-refresh-btn",
                                "refresh",
                                tokens.text_secondary,
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, _window, cx| {
                                    this.core.reload_from_db();
                                    this.push_toast("Reloaded hosts from local database");
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            primary_cta_button("fleet-new-host-btn", "+ New Host", tokens)
                                .on_click(cx.listener(|this, _ev, _window, cx| {
                                    this.fleet_search_focused = false;
                                    this.open_add_host_modal();
                                    cx.notify();
                                })),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(filter_chips)
                .child(
                    div()
                        .id("fleet-pq-only-toggle")
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .px(px(9.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(if pq_only {
                            tokens.tint(tokens.status_ok, 0.16)
                        } else {
                            tokens.tint(tokens.text_primary, 0.04)
                        })
                        .border_1()
                        .border_color(if pq_only {
                            tokens.tint(tokens.status_ok, 0.42)
                        } else {
                            tokens.border_subtle
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.fleet_pq_only = !this.fleet_pq_only;
                            cx.notify();
                        }))
                        .child(status_dot(
                            if pq_only {
                                tokens.status_ok
                            } else {
                                tokens.text_muted
                            },
                            5.0,
                        ))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if pq_only {
                                    tokens.status_ok
                                } else {
                                    tokens.text_secondary
                                })
                                .child("PQ Only"),
                        ),
                ),
        );

    // Main content: empty state OR 2-column host cards grid
    let main_area = if ws.core.fleet.is_empty() {
        render_empty_fleet(tokens, cx)
    } else if filtered.is_empty() {
        render_no_matches(tokens, cx)
    } else {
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
                let item_name = item.name.clone();
                let item_name_del = item.name.clone();
                let item_id = item.id;
                let selected = ws.batch_selected_hosts.contains(&item_id);
                let group_label = item
                    .tags
                    .first()
                    .cloned()
                    .unwrap_or_else(|| item.source_kind.clone());

                row = row.child(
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
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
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
                                        .child(pqc_badge(&item.pqc, tokens)),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .when_some(item.latency_ms, |el, ms| {
                                            el.child(
                                                div()
                                                    .font_family(FONT_MONO)
                                                    .text_size(px(10.5))
                                                    .text_color(tokens.text_muted)
                                                    .child(format!("{ms} ms")),
                                            )
                                        })
                                        .child(
                                            icon_button(
                                                ("fleet-delete", item_id.as_u128() as usize),
                                                "trash",
                                                tokens.status_err,
                                                tokens,
                                            )
                                            .on_click(
                                                cx.listener(move |this, _ev, _window, cx| {
                                                    this.batch_selected_hosts
                                                        .retain(|id| *id != item_id);
                                                    match this.core.delete_connection(item_id) {
                                                        Ok(true) => {
                                                            this.push_toast(format!(
                                                                "Deleted connection '{item_name_del}'"
                                                            ));
                                                        }
                                                        Ok(false) => {
                                                            this.push_toast(format!(
                                                                "Connection '{item_name_del}' was not found in DB"
                                                            ));
                                                        }
                                                        Err(err) => {
                                                            this.push_toast(format!(
                                                                "Delete failed ({item_name_del}): {err}"
                                                            ));
                                                        }
                                                    }
                                                    cx.notify();
                                                }),
                                            ),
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
                                        .child(
                                            ghost_button(
                                                ("fleet-batch-toggle", item_id.as_u128() as usize),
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
                                            primary_cta_button(
                                                ("fleet-connect", item_id.as_u128() as usize),
                                                "Connect",
                                                tokens,
                                            )
                                            .on_click(cx.listener(
                                                move |this, _ev, window, cx| {
                                                    this.fleet_search_focused = false;
                                                    match this.core.connect_fleet_item(item_id) {
                                                        Ok(_) => {
                                                            window.focus(&this.focus_handle, cx);
                                                            this.push_toast(format!(
                                                                "Connected to {item_name}"
                                                            ));
                                                        }
                                                        Err(err) => {
                                                            this.push_toast(format!(
                                                                "Connect failed ({item_name}): {err}"
                                                            ));
                                                        }
                                                    }
                                                    cx.notify();
                                                },
                                            )),
                                        ),
                                ),
                        ),
                );
            }
            if chunk.len() == 1 {
                row = row.child(div().flex_1());
            }
            cards_list = cards_list.child(row);
        }

        cards_list.into_any_element()
    };

    let mut content_row = div().flex().flex_row().flex_1().min_h_0().child(main_area);

    // Parallel Batch Exec side panel ONLY shown when at least one host is selected
    if !ws.batch_selected_hosts.is_empty() {
        content_row = content_row
            .child(col_resize_handle(
                "fleet-batch-col-resize",
                ResizeTarget::FleetBatchCol,
                ws,
                tokens,
                cx,
            ))
            .child(render_batch_panel(ws, tokens, cx));
    }

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(16.0))
        .py(px(8.0))
        .gap(px(12.0))
        .child(toolbar)
        .child(content_row)
        .into_any_element()
}

fn matches_source_filter(item: &bssh_gui_core::FleetItem, filter: &str) -> bool {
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
                this.fleet_pq_only = false;
                cx.notify();
            })),
        )
        .into_any_element()
}

fn render_batch_panel(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let selected_items: Vec<_> = ws
        .batch_selected_hosts
        .iter()
        .filter_map(|id| ws.core.fleet.iter().find(|item| item.id == *id))
        .collect();
    let batch_count = selected_items.len();

    let mut rows = div()
        .id("fleet-batch-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(14.0))
        .gap(px(8.0))
        .overflow_y_scroll();

    for item in &selected_items {
        let item_id = item.id;
        rows = rows.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(10.0))
                .py(px(7.0))
                .gap(px(8.0))
                .rounded(px(8.0))
                .bg(tokens.tint(tokens.bg_base, 0.50))
                .border_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(1.5))
                        .min_w_0()
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tokens.text_primary)
                                .truncate()
                                .child(item.name.clone()),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(9.5))
                                .text_color(tokens.text_muted)
                                .truncate()
                                .child(item.host_uri.clone()),
                        ),
                )
                .child(
                    icon_button(
                        ("batch-remove", item_id.as_u128() as usize),
                        "x",
                        tokens.text_muted,
                        tokens,
                    )
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.batch_selected_hosts.retain(|id| *id != item_id);
                        cx.notify();
                    })),
                ),
        );
    }

    let selected_ids: Vec<_> = selected_items.iter().map(|i| i.id).collect();
    rows = rows.child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .pt(px(6.0))
            .child(
                primary_cta_button("batch-open-all-btn", "Open Selected", tokens)
                    .flex_1()
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        let mut opened = 0usize;
                        for id in &selected_ids {
                            if this.core.connect_fleet_item(*id).is_ok() {
                                opened += 1;
                            }
                        }
                        window.focus(&this.focus_handle, cx);
                        this.push_toast(format!("Opened {opened} batch session(s)"));
                        cx.notify();
                    })),
            )
            .child(
                ghost_button("batch-clear-btn", "Clear", tokens.text_secondary, tokens).on_click(
                    cx.listener(|this, _ev, _window, cx| {
                        this.batch_selected_hosts.clear();
                        cx.notify();
                    }),
                ),
            ),
    );

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .w(px(ws.clamp_panel_width(
            ws.splits.fleet_batch_width,
            230.0,
            420.0,
        )))
        .flex_shrink_0()
        .min_h_0()
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(14.0))
                .py(px(10.0))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .child(icon("radio", 13.5, tokens.accent_sage))
                        .child(section_eyebrow("PARALLEL BATCH", tokens)),
                )
                .child(pill_chip(
                    format!("{batch_count} selected"),
                    tokens.accent_sage,
                    tokens,
                )),
        )
        .child(rows)
        .into_any_element()
}
