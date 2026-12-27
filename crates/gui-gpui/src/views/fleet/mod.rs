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
pub(crate) mod sources_panel;

use std::collections::BTreeSet;

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, icon_button, pill_chip, primary_cta_button, sculpted_card, section_eyebrow,
    status_dot, tinted_button,
};
use crate::components::resize_handle::{ResizeTarget, col_resize_handle};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

const SOURCE_FILTERS: [&str; 8] = [
    "All",
    "SSH",
    "PVE",
    "vSphere",
    "Cloud",
    "K8s",
    "Docker",
    "Tailscale",
];

#[inline]
fn contains_ascii_icase(haystack: &str, needle_lower: &str) -> bool {
    let needle = needle_lower.as_bytes();
    if needle.is_empty() {
        return true;
    }
    let hay = haystack.as_bytes();
    if needle.len() > hay.len() {
        return false;
    }
    hay.windows(needle.len()).any(|window| {
        window
            .iter()
            .zip(needle.iter())
            .all(|(a, b)| a.to_ascii_lowercase() == *b)
    })
}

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
    let grouped_view = ws.fleet_grouped_view;
    let cloud_sources_enabled = ws.core.settings.modules.cloud_sources;
    let sources_open = ws.fleet_sources_open && cloud_sources_enabled;
    let show_onboarding_banner = ws.core.fleet.is_empty() && !ws.fleet_banner_dismissed;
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
            contains_ascii_icase(&item.name, &search_query)
                || contains_ascii_icase(&item.host_uri, &search_query)
                || contains_ascii_icase(&item.source_kind, &search_query)
                || item
                    .source_name
                    .as_deref()
                    .is_some_and(|s| contains_ascii_icase(s, &search_query))
                || item
                    .console_uri
                    .as_deref()
                    .is_some_and(|s| contains_ascii_icase(s, &search_query))
                || item.provider_meta.as_ref().is_some_and(|meta| {
                    meta.node
                        .as_deref()
                        .is_some_and(|s| contains_ascii_icase(s, &search_query))
                        || meta
                            .cluster
                            .as_deref()
                            .is_some_and(|s| contains_ascii_icase(s, &search_query))
                        || meta
                            .pool
                            .as_deref()
                            .is_some_and(|s| contains_ascii_icase(s, &search_query))
                })
                || item
                    .tags
                    .iter()
                    .any(|t| contains_ascii_icase(t, &search_query))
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
                .flex_wrap()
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
                            this.source_active_key = None;
                            this.bulk_bastion_active = None;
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
                                            this.source_active_key = None;
                                            this.source_pending_remove = None;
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
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(filter_chips)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(7.0))
                        .flex_shrink_0()
                        .child(render_view_toggle(grouped_view, tokens, cx))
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
                ),
        )
        .when_some(tag_chips_row, |el, row| el.child(row));

    let bulk_bastion_bar =
        (!ws.batch_selected_hosts.is_empty()).then(|| render_bulk_bastion_bar(ws, tokens, cx));
    let onboarding_banner = show_onboarding_banner.then(|| render_onboarding_banner(tokens, cx));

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
        .when_some(onboarding_banner, |el, banner| el.child(banner))
        .when(sources_open, |el| {
            el.child(sources_panel::render_sources_panel(ws, tokens, cx))
        })
        .when_some(bulk_bastion_bar, |el, bar| el.child(bar))
        .child(content_row)
        .into_any_element()
}

fn render_view_toggle(
    grouped_view: bool,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let hover_wash = tokens.hover_wash();
    let option = |id: &'static str, label: &'static str, active: bool, target_grouped: bool| {
        div()
            .id(id)
            .px(px(8.5))
            .py(px(3.0))
            .rounded(px(4.5))
            .bg(if active {
                tokens.cta_bg
            } else {
                tokens.tint(tokens.text_primary, 0.0)
            })
            .font_family(FONT_MONO)
            .text_size(px(10.5))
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
                this.fleet_grouped_view = target_grouped;
                cx.notify();
            }))
            .child(label)
    };

    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(6.0))
        .bg(tokens.tint(tokens.text_primary, 0.04))
        .border_1()
        .border_color(tokens.border_subtle)
        .child(option("fleet-view-flat", "Flat", !grouped_view, false))
        .child(option("fleet-view-grouped", "Grouped", grouped_view, true))
        .into_any_element()
}

fn render_onboarding_banner(tokens: &PaletteTokens, cx: &mut Context<BsshWorkspace>) -> AnyElement {
    sculpted_card(tokens)
        .flex()
        .flex_col()
        .px(px(16.0))
        .py(px(13.0))
        .gap(px(10.0))
        .flex_shrink_0()
        .border_color(tokens.tint(tokens.accent_sage, 0.32))
        .bg(tokens.tint(tokens.accent_sage, 0.06))
        .child(
            div()
                .flex()
                .flex_row()
                .items_start()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(30.0))
                                .h(px(30.0))
                                .flex_shrink_0()
                                .rounded(px(8.0))
                                .bg(tokens.tint(tokens.accent_sage, 0.14))
                                .border_1()
                                .border_color(tokens.tint(tokens.accent_sage, 0.30))
                                .child(icon("sparkles", 14.0, tokens.accent_sage)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_primary)
                                        .child("Discover your infrastructure in seconds"),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(tokens.text_secondary)
                                        .child(
                                            "Scan local SSH, Tailscale, Docker, Kubernetes, or connect Proxmox, VMware, and cloud accounts directly.",
                                        ),
                                ),
                        ),
                )
                .child(
                    icon_button("fleet-banner-dismiss", "x", tokens.text_muted, tokens).on_click(
                        cx.listener(|this, _ev, _window, cx| {
                            this.fleet_banner_dismissed = true;
                            cx.notify();
                        }),
                    ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(
                    primary_cta_button(
                        "fleet-onboard-discover",
                        "Auto-Discover Local Sources",
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.fleet_search_focused = false;
                        if !this.core.settings.modules.cloud_sources {
                            this.core.settings.modules.cloud_sources = true;
                            this.persist_settings();
                        }
                        this.fleet_sources_open = true;
                        this.source_discover_open = true;
                        let detected = this.core.discover_local_sources();
                        if detected.is_empty() {
                            this.push_toast("Discovery opened — no new local sources detected");
                        } else {
                            this.push_toast(format!(
                                "Discovered {} local infrastructure source(s)",
                                detected.len()
                            ));
                        }
                        cx.notify();
                    })),
                )
                .child(
                    ghost_button(
                        "fleet-onboard-add-source",
                        "Add Proxmox / VMware / Cloud",
                        tokens.text_secondary,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.fleet_search_focused = false;
                        if !this.core.settings.modules.cloud_sources {
                            this.core.settings.modules.cloud_sources = true;
                            this.persist_settings();
                        }
                        this.fleet_sources_open = true;
                        this.source_discover_open = false;
                        cx.notify();
                    })),
                ),
        )
        .into_any_element()
}

fn render_bulk_bastion_bar(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let selected_count = ws.batch_selected_hosts.len();
    let selected_ids = ws.batch_selected_hosts.clone();
    let clear_ids = selected_ids.clone();
    let open = ws.bulk_bastion_open;
    let bastion_focused = open && ws.bulk_bastion_active == Some(0);
    let user_focused = open && ws.bulk_bastion_active == Some(1);

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .px(px(12.0))
        .py(px(9.0))
        .gap(px(8.0))
        .flex_shrink_0()
        .border_color(tokens.tint(tokens.accent_sage, 0.30))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(pill_chip(
                            format!("{selected_count} selected"),
                            tokens.accent_sage,
                            tokens,
                        ))
                        .child(
                            tinted_button(
                                "fleet-bulk-bastion-toggle",
                                "Set Bastion…",
                                tokens.accent_steel,
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, window, cx| {
                                    this.bulk_bastion_open = !this.bulk_bastion_open;
                                    if this.bulk_bastion_open {
                                        this.bulk_bastion_active = Some(0);
                                        this.fleet_search_focused = false;
                                        this.batch_cmd_focused = false;
                                        this.source_active_key = None;
                                        window.focus(&this.focus_handle, cx);
                                    } else {
                                        this.bulk_bastion_active = None;
                                    }
                                    cx.notify();
                                },
                            )),
                        ),
                )
                .child(
                    ghost_button(
                        "fleet-bulk-clear-selection",
                        "Clear Selection",
                        tokens.text_secondary,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.batch_selected_hosts.clear();
                        this.bulk_bastion_open = false;
                        this.bulk_bastion_active = None;
                        cx.notify();
                    })),
                ),
        )
        .when(open, |el| {
            el.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .pt(px(2.0))
                    .border_t_1()
                    .border_color(tokens.border_subtle)
                    .child(
                        div().flex_1().min_w(px(200.0)).child(
                            render_text_field(
                                "fleet-bulk-bastion-input",
                                &ws.bulk_bastion_field,
                                bastion_focused,
                                Some("network"),
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, window, cx| {
                                    this.bulk_bastion_active = Some(0);
                                    this.fleet_search_focused = false;
                                    this.batch_cmd_focused = false;
                                    this.source_active_key = None;
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                },
                            )),
                        ),
                    )
                    .child(
                        div().w(px(190.0)).flex_shrink_0().child(
                            render_text_field(
                                "fleet-bulk-bastion-user-input",
                                &ws.bulk_bastion_user_field,
                                user_focused,
                                Some("users"),
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, window, cx| {
                                    this.bulk_bastion_active = Some(1);
                                    this.fleet_search_focused = false;
                                    this.batch_cmd_focused = false;
                                    this.source_active_key = None;
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                },
                            )),
                        ),
                    )
                    .child(
                        primary_cta_button("fleet-bulk-bastion-apply", "Apply", tokens).on_click(
                            cx.listener(move |this, _ev, _window, cx| {
                                let raw_b = this.bulk_bastion_field.value.trim().to_string();
                                let raw_u = this.bulk_bastion_user_field.value.trim().to_string();
                                let bastion = (!raw_b.is_empty()).then_some(raw_b.as_str());
                                let user = (!raw_u.is_empty()).then_some(raw_u.as_str());
                                match this.core.bulk_set_bastion(&selected_ids, bastion, user) {
                                    Ok(count) => {
                                        this.bulk_bastion_open = false;
                                        this.bulk_bastion_active = None;
                                        this.bulk_bastion_field.clear();
                                        this.bulk_bastion_user_field.clear();
                                        let verb = if bastion.is_some() {
                                            "Updated bastion on"
                                        } else {
                                            "Cleared bastion on"
                                        };
                                        this.push_toast(format!("{verb} {count} host(s)"));
                                    }
                                    Err(err) => {
                                        this.push_toast(format!("Bulk bastion failed: {err}"));
                                    }
                                }
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        ghost_button(
                            "fleet-bulk-bastion-clear",
                            "Clear Bastion",
                            tokens.text_secondary,
                            tokens,
                        )
                        .on_click(cx.listener(
                            move |this, _ev, _window, cx| {
                                match this.core.bulk_set_bastion(&clear_ids, None, None) {
                                    Ok(count) => {
                                        this.bulk_bastion_open = false;
                                        this.bulk_bastion_active = None;
                                        this.bulk_bastion_field.clear();
                                        this.bulk_bastion_user_field.clear();
                                        this.push_toast(format!(
                                            "Cleared bastion on {count} host(s)"
                                        ));
                                    }
                                    Err(err) => {
                                        this.push_toast(format!("Clear bastion failed: {err}"));
                                    }
                                }
                                cx.notify();
                            },
                        )),
                    ),
            )
        })
        .into_any_element()
}
