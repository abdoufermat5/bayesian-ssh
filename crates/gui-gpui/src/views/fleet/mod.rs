//! Fleet Inventory view (`WorkspaceMode::Fleet`).
//!
//! - Search bar, source filter chips, dynamic tag filter chips, `PQ Only` toggle,
//!   conditional `Sources` panel toggle (`modules.cloud_sources`), `Import SSH`,
//!   DB refresh icon button, and `+ New Host` primary CTA
//! - 2-column host cards with `Connect`, `Files`, `Duplicate`, `Copy SSH`, `Edit`, `+ Batch`, `Delete`
//! - Collapsible Inventory Sources panel (`sources_panel`)
//! - Contextual Parallel Batch Exec panel (`batch_matrix`) with scrollable per-host outputs

mod batch_matrix;
mod host_cards;
mod sources_panel;

use std::collections::BTreeSet;

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, icon_button, pill_chip, primary_cta_button, sculpted_card, section_eyebrow,
    status_dot,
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
    let active_tag = ws.fleet_tag_filter.as_deref();
    let pq_only = ws.fleet_pq_only;
    let cloud_sources_enabled = ws.core.settings.modules.cloud_sources;
    let sources_open = ws.fleet_sources_open && cloud_sources_enabled;
    let search_query = ws.fleet_search_field.value.trim().to_ascii_lowercase();

    let mut unique_tags = BTreeSet::new();
    for item in &ws.core.fleet {
        for tag in &item.tags {
            let trimmed = tag.trim();
            if !trimmed.is_empty() {
                unique_tags.insert(trimmed.to_string());
            }
        }
    }
    let all_tags: Vec<String> = unique_tags.into_iter().collect();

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
            if let Some(tag_filter) = active_tag
                && !item.tags.iter().any(|t| t.eq_ignore_ascii_case(tag_filter))
            {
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

    let hover_wash = tokens.hover_wash();
    let mut filter_chips = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .flex_wrap();
    for (idx, src) in SOURCE_FILTERS.into_iter().enumerate() {
        let active = active_filter == src;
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

    let mut tag_chips_row = None;
    if !all_tags.is_empty() {
        let mut row = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(5.0))
            .child(section_eyebrow("TAGS", tokens));

        let clear_active = active_tag.is_none();
        row = row.child(
            div()
                .id("fleet-tag-all")
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(5.0))
                .bg(if clear_active {
                    tokens.tint(tokens.accent_steel, 0.16)
                } else {
                    tokens.tint(tokens.text_primary, 0.04)
                })
                .border_1()
                .border_color(if clear_active {
                    tokens.tint(tokens.accent_steel, 0.42)
                } else {
                    tokens.border_subtle
                })
                .font_family(FONT_MONO)
                .text_size(px(10.0))
                .font_weight(if clear_active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if clear_active {
                    tokens.accent_steel
                } else {
                    tokens.text_muted
                })
                .cursor_pointer()
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.fleet_tag_filter = None;
                    cx.notify();
                }))
                .child("All Tags"),
        );

        for (idx, tag) in all_tags.iter().enumerate() {
            let tag_val = tag.clone();
            let active = active_tag.is_some_and(|t| t.eq_ignore_ascii_case(tag));
            row = row.child(
                div()
                    .id(("fleet-tag-chip", idx))
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(5.0))
                    .bg(if active {
                        tokens.tint(tokens.accent_sage, 0.16)
                    } else {
                        tokens.tint(tokens.text_primary, 0.04)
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
                    .cursor_pointer()
                    .when(!active, |el| el.hover(move |s| s.bg(hover_wash)))
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        if this
                            .fleet_tag_filter
                            .as_deref()
                            .is_some_and(|t| t.eq_ignore_ascii_case(&tag_val))
                        {
                            this.fleet_tag_filter = None;
                        } else {
                            this.fleet_tag_filter = Some(tag_val.clone());
                        }
                        cx.notify();
                    }))
                    .child(format!("#{tag}")),
            );
        }
        tag_chips_row = Some(row);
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
                    div().flex_1().min_w(px(180.0)).max_w(px(400.0)).child(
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
                            ghost_button(
                                "fleet-import-ssh-btn",
                                "Import SSH",
                                tokens.text_secondary,
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, _window, cx| {
                                    match this.core.import_ssh_config() {
                                        Ok(count) => this.push_toast(format!(
                                            "Imported {count} host(s) from ~/.ssh/config"
                                        )),
                                        Err(err) => this
                                            .push_toast(format!("SSH config import failed: {err}")),
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                        .when(cloud_sources_enabled, |el| {
                            el.child(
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
                                    .when(!sources_open, |b| b.hover(move |s| s.bg(sources_hover)))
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
                        })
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
        )
        .when_some(tag_chips_row, |el, row| el.child(row));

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
