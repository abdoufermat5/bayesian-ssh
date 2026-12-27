//! Fleet Inventory view (`WorkspaceMode::Fleet`).
//!
//! 100% real data from `ws.core.fleet` and `ws.core.list_sources()`:
//! - Search bar, source filter chips, `PQ Only` toggle, `Sources` panel toggle,
//!   DB refresh icon button, and `+ New Host` primary CTA
//! - 2-column host cards with 1-click `Connect`, `Edit`, `+ Batch`, and `Delete`
//! - Collapsible Inventory Sources panel (`sources_panel`)
//! - Contextual Parallel Batch Exec panel (`batch_matrix`) when hosts are selected

mod batch_matrix;
mod host_cards;
mod sources_panel;

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    icon_button, pill_chip, primary_cta_button, sculpted_card, status_dot,
};
use crate::components::resize_handle::{ResizeTarget, col_resize_handle};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

const SOURCE_FILTERS: [&str; 7] = ["All", "SSH", "PVE", "vSphere", "K8s", "Docker", "SSM"];

/// Renders the Fleet Inventory stage, optional Inventory Sources panel,
/// and contextual Parallel Batch Exec panel.
pub fn render_fleet(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_filter = ws.fleet_source_filter;
    let pq_only = ws.fleet_pq_only;
    let sources_open = ws.fleet_sources_open;
    let search_query = ws.fleet_search_field.value.trim().to_ascii_lowercase();

    let filtered: Vec<_> = ws
        .core
        .fleet
        .iter()
        .filter(|item| {
            if pq_only && !item.pqc.is_pq() {
                return false;
            }
            if active_filter != "All" && !host_cards::matches_source_filter(item, active_filter) {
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

    let sources_hover = tokens.hover_wash();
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
                            this.batch_cmd_focused = false;
                            this.source_active_field = None;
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
                            div()
                                .id("fleet-sources-toggle")
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .h(px(28.0))
                                .px(px(10.0))
                                .rounded(px(6.0))
                                .bg(if sources_open {
                                    tokens.tint(tokens.accent_sage, 0.16)
                                } else {
                                    tokens.tint(tokens.text_primary, 0.04)
                                })
                                .border_1()
                                .border_color(if sources_open {
                                    tokens.tint(tokens.accent_sage, 0.44)
                                } else {
                                    tokens.border_subtle
                                })
                                .text_size(px(11.5))
                                .font_weight(if sources_open {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if sources_open {
                                    tokens.accent_sage
                                } else {
                                    tokens.text_secondary
                                })
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .when(!sources_open, |el| el.hover(move |s| s.bg(sources_hover)))
                                .on_click(cx.listener(|this, _ev, _window, cx| {
                                    this.fleet_sources_open = !this.fleet_sources_open;
                                    if !this.fleet_sources_open {
                                        this.source_active_field = None;
                                    }
                                    cx.notify();
                                }))
                                .child(icon(
                                    "globe",
                                    13.0,
                                    if sources_open {
                                        tokens.accent_sage
                                    } else {
                                        tokens.text_muted
                                    },
                                ))
                                .child("Sources"),
                        )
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

    let main_area = host_cards::render_host_cards_area(ws, &filtered, tokens, cx);

    let mut content_row = div().flex().flex_row().flex_1().min_h_0().child(main_area);

    if !ws.batch_selected_hosts.is_empty() {
        content_row = content_row
            .child(col_resize_handle(
                "fleet-batch-col-resize",
                ResizeTarget::FleetBatchCol,
                ws,
                tokens,
                cx,
            ))
            .child(batch_matrix::render_batch_panel(ws, tokens, cx));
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
        .when(sources_open, |el| {
            el.child(sources_panel::render_sources_panel(ws, tokens, cx))
        })
        .child(content_row)
        .into_any_element()
}
