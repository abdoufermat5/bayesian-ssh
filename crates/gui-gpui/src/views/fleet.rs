//! Fleet Inventory view (`WorkspaceMode::Fleet`, Penpot 04).
//!
//! 2-column Spatial Host Cards with source badges (`SSH`, `PVE`, `vSphere`, `K8s`, `Docker`,
//! `AWS SSM`), `PQ`/`CL` badges, search/filter bar, and Parallel Batch Exec matrix.

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, pqc_badge, primary_cta_button, sculpted_card, section_eyebrow,
    source_badge, status_dot,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens};

const SOURCE_FILTERS: [&str; 7] = ["All", "SSH", "PVE", "vSphere", "K8s", "Docker", "AWS SSM"];

/// Renders the Fleet Inventory + Parallel Batch Exec stage.
pub fn render_fleet(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_filter = ws.fleet_source_filter;
    let pq_only = ws.fleet_pq_only;

    let filtered: Vec<_> = ws
        .core
        .fleet
        .iter()
        .filter(|item| {
            if pq_only && !item.pqc.is_pq() {
                return false;
            }
            if active_filter == "All" {
                return true;
            }
            item.source_kind
                .to_ascii_lowercase()
                .contains(&active_filter.to_ascii_lowercase())
        })
        .collect();

    // Filter toolbar
    let mut filter_chips = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_wrap();
    for (idx, src) in SOURCE_FILTERS.into_iter().enumerate() {
        let active = active_filter == src;
        filter_chips = filter_chips.child(
            div()
                .id(("fleet-src-filter", idx))
                .px(px(10.0))
                .py(px(4.5))
                .rounded_full()
                .bg(if active {
                    tokens.cta_bg
                } else {
                    tokens.tint(tokens.text_primary, 0.05)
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
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.fleet_source_filter = src;
                    cx.notify();
                }))
                .child(src),
        );
    }

    // 2-column spatial cards grid built via paired rows
    let mut cards_list = div()
        .id("fleet-cards-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap(px(10.0))
        .overflow_y_scroll();

    for chunk in filtered.chunks(2) {
        let mut row = div().flex().flex_row().w_full().gap(px(10.0));
        for item in chunk {
            let item_name = item.name.clone();
            let item_id = item.id;
            let selected = ws.batch_selected_hosts.contains(&item_id);
            let latency_label = item
                .latency_ms
                .map(|ms| format!("{ms} ms"))
                .unwrap_or_else(|| "--".to_string());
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
                                    .child(source_badge(&item.source_kind, tokens))
                                    .child(pqc_badge(&item.pqc, tokens)),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.5))
                                    .text_color(tokens.text_muted)
                                    .child(latency_label),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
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
                                        .on_click(
                                            cx.listener(move |this, _ev, _window, cx| {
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
                                            }),
                                        ),
                                    )
                                    .child(
                                        primary_cta_button(
                                            ("fleet-connect", item_id.as_u128() as usize),
                                            "Connect",
                                            tokens,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _ev, window, cx| {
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
                                            }),
                                        ),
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

    // Parallel Batch Exec matrix panel
    let batch_count = ws.batch_selected_hosts.len();
    let matrix = sculpted_card(tokens)
        .flex()
        .flex_col()
        .w(px(330.0))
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
                .child(section_eyebrow("PARALLEL BATCH EXEC", tokens))
                .child(pill_chip(
                    format!("{batch_count} selected"),
                    tokens.accent_sage,
                    tokens,
                )),
        )
        .child(
            div()
                .id("fleet-batch-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .p(px(14.0))
                .gap(px(10.0))
                .overflow_y_scroll()
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .bg(tokens.bg_base)
                        .border_1()
                        .border_color(tokens.border_subtle)
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(tokens.text_primary)
                        .child("uptime && df -h / && uname -r"),
                )
                .child(batch_matrix_row(
                    "prod-db-01",
                    "OK · 0.42s",
                    tokens.status_ok,
                    tokens,
                ))
                .child(batch_matrix_row(
                    "pve://node01/lxc/104",
                    "OK · 0.31s",
                    tokens.status_ok,
                    tokens,
                ))
                .child(batch_matrix_row(
                    "k8s://prod/gateway",
                    "OK · 0.58s",
                    tokens.status_ok,
                    tokens,
                ))
                .child(batch_matrix_row(
                    "edge-legacy-01",
                    "WARN · CL",
                    tokens.ai_amber,
                    tokens,
                ))
                .child(
                    primary_cta_button("batch-run-btn", "Run Parallel Batch", tokens)
                        .w_full()
                        .py(px(8.0))
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            this.push_toast(format!(
                                "Queued parallel batch across {} host(s)",
                                batch_count.max(1)
                            ));
                            cx.notify();
                        })),
                ),
        );

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(14.0))
        .py(px(6.0))
        .gap(px(12.0))
        .child(
            sculpted_card(tokens)
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(14.0))
                .py(px(10.0))
                .gap(px(12.0))
                .flex_shrink_0()
                .child(filter_chips)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("fleet-pq-only-toggle")
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .px(px(9.0))
                                .py(px(4.5))
                                .rounded_full()
                                .bg(if pq_only {
                                    tokens.tint(tokens.status_ok, 0.18)
                                } else {
                                    tokens.tint(tokens.text_primary, 0.05)
                                })
                                .border_1()
                                .border_color(if pq_only {
                                    tokens.tint(tokens.status_ok, 0.48)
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
                        )
                        .child(pill_chip(
                            format!("{} hosts", filtered.len()),
                            tokens.text_secondary,
                            tokens,
                        )),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_h_0()
                .gap(px(12.0))
                .child(cards_list)
                .child(matrix),
        )
        .into_any_element()
}

fn batch_matrix_row(
    host: &'static str,
    result: &'static str,
    color: gpui::Rgba,
    tokens: &PaletteTokens,
) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(8.0))
        .bg(tokens.tint(tokens.bg_base, 0.48))
        .border_1()
        .border_color(tokens.border_subtle)
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .text_color(tokens.text_primary)
                .truncate()
                .child(host),
        )
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .whitespace_nowrap()
                .child(result),
        )
        .into_any_element()
}
