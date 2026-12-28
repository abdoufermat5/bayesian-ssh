//! Fleet Inventory view (`WorkspaceMode::Fleet`).
//!
//! - Search bar, source filter chips, dynamic tag filter chips, `PQ Only` toggle,
//!   conditional `Sources` panel toggle (`modules.cloud_sources`), `Import SSH`,
//!   DB refresh icon button, and `+ New Host` primary CTA
//! - 2-column host cards with `Connect`, `Files`, `Duplicate`, `Copy SSH`, `Edit`, `+ Batch`, `Delete`
//! - Collapsible Inventory Sources panel (`sources_panel`)
//! - Contextual Parallel Batch Exec panel (`batch_matrix`) with scrollable per-host outputs

mod batch_matrix;
mod details;
mod host_cards;
pub(crate) mod sources_panel;
mod toolbar;

use std::collections::BTreeSet;

use gpui::{AnyElement, Context, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::resize_handle::{ResizeTarget, col_resize_handle};
use crate::theme_bridge::PaletteTokens;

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

    let toolbar = toolbar::render_fleet_toolbar(
        ws,
        filtered.len(),
        &all_tags,
        active_filter,
        active_tag,
        pq_only,
        grouped_view,
        cloud_sources_enabled,
        sources_open,
        tokens,
        cx,
    );

    let bulk_bastion_bar = (!ws.batch_selected_hosts.is_empty())
        .then(|| details::render_bulk_bastion_bar(ws, tokens, cx));
    let onboarding_banner =
        show_onboarding_banner.then(|| details::render_onboarding_banner(tokens, cx));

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
