//! 2-column host cards grid, collapsible grouped tree view, and honest empty states for Fleet.

mod actions;
mod card;

use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};

use bssh_gui_core::app_core::FleetItem;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};
use uuid::Uuid;

pub(super) use self::actions::matches_source_filter;
use self::actions::{render_empty_fleet, render_no_matches};
use self::card::render_host_card;
use crate::app::BsshWorkspace;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

fn stable_hash(key: &str) -> usize {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish() as usize
}

fn group_level1_key(item: &FleetItem) -> String {
    let source_name = item
        .source_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let cluster = item
        .provider_meta
        .as_ref()
        .and_then(|m| m.cluster.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(name) = source_name {
        format!("{name} ({})", item.source_kind)
    } else if let Some(cl) = cluster {
        format!("{cl} ({})", item.source_kind)
    } else if item.source_id.is_some() {
        item.source_kind.clone()
    } else {
        "Manual SSH".to_string()
    }
}

fn is_hypervisor_node_host(item: &FleetItem, node_key: &str) -> bool {
    if item
        .provider_meta
        .as_ref()
        .and_then(|m| m.resource_kind.as_deref())
        .is_some_and(|k| {
            let l = k.to_ascii_lowercase();
            l.contains("node") || l.contains("hypervisor") || l.contains("host")
        })
    {
        return true;
    }
    !node_key.is_empty() && item.name.eq_ignore_ascii_case(node_key)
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

    let rank_map: HashMap<Uuid, usize> = ws
        .core
        .fleet
        .iter()
        .enumerate()
        .map(|(i, h)| (h.id, i + 1))
        .collect();

    let mut cards_list = div()
        .id("fleet-cards-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .gap(px(10.0))
        .overflow_y_scroll();

    if ws.fleet_grouped_view {
        let mut groups: BTreeMap<String, BTreeMap<String, Vec<&FleetItem>>> = BTreeMap::new();
        for item in filtered {
            let g_key = group_level1_key(item);
            let n_key = item
                .provider_meta
                .as_ref()
                .and_then(|m| m.node.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("")
                .to_string();
            groups
                .entry(g_key)
                .or_default()
                .entry(n_key)
                .or_default()
                .push(*item);
        }

        for (group_key, subgroups) in groups {
            let total_in_group: usize = subgroups.values().map(Vec::len).sum();
            let collapse_key = format!("g:{group_key}");
            let group_collapsed = ws.fleet_collapsed_groups.contains(&collapse_key);
            let has_node_subgroups = subgroups.keys().any(|k| !k.is_empty());

            let mut section =
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap(px(8.0))
                    .child(render_group_header(
                        ("fleet-group-hdr", stable_hash(&collapse_key)),
                        &group_key,
                        total_in_group,
                        group_collapsed,
                        collapse_key,
                        false,
                        tokens,
                        cx,
                    ));

            if !group_collapsed {
                for (node_key, mut items) in subgroups {
                    if has_node_subgroups && !node_key.is_empty() {
                        items.sort_by_key(|item| !is_hypervisor_node_host(item, &node_key));
                        let node_collapse_key = format!("n:{group_key}/{node_key}");
                        let node_collapsed = ws.fleet_collapsed_groups.contains(&node_collapse_key);
                        let mut node_section = div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .pl(px(14.0))
                            .gap(px(8.0))
                            .child(render_group_header(
                                ("fleet-node-hdr", stable_hash(&node_collapse_key)),
                                &node_key,
                                items.len(),
                                node_collapsed,
                                node_collapse_key,
                                true,
                                tokens,
                                cx,
                            ));
                        if !node_collapsed {
                            node_section = node_section
                                .child(render_cards_grid(ws, &items, &rank_map, tokens, cx));
                        }
                        section = section.child(node_section);
                    } else {
                        section =
                            section.child(render_cards_grid(ws, &items, &rank_map, tokens, cx));
                    }
                }
            }

            cards_list = cards_list.child(section);
        }
    } else {
        cards_list = cards_list.child(render_cards_grid(ws, filtered, &rank_map, tokens, cx));
    }

    cards_list.into_any_element()
}

#[expect(
    clippy::too_many_arguments,
    reason = "group and node headers share one renderer with explicit metadata parameters"
)]
fn render_group_header(
    id: (&'static str, usize),
    title: &str,
    count: usize,
    collapsed: bool,
    collapse_key: String,
    is_node: bool,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let host_word = if count == 1 { "host" } else { "hosts" };
    let hover_wash = tokens.hover_wash();
    let accent = if is_node {
        tokens.accent_steel
    } else {
        tokens.accent_sage
    };
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .w_full()
        .px(px(10.0))
        .py(px(if is_node { 5.0 } else { 7.0 }))
        .rounded(px(7.0))
        .bg(tokens.tint(accent, if is_node { 0.05 } else { 0.08 }))
        .border_1()
        .border_color(tokens.tint(accent, if is_node { 0.16 } else { 0.24 }))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_wash))
        .on_click(cx.listener(move |this, _ev, _window, cx| {
            if !this.fleet_collapsed_groups.remove(&collapse_key) {
                this.fleet_collapsed_groups.insert(collapse_key.clone());
            }
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .min_w_0()
                .child(icon(
                    if collapsed {
                        "chevron-right"
                    } else {
                        "chevron-down"
                    },
                    12.5,
                    accent,
                ))
                .child(icon(if is_node { "server" } else { "globe" }, 12.5, accent))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(if is_node { 11.0 } else { 11.5 }))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .truncate()
                        .child(title.to_string()),
                ),
        )
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(10.0))
                .text_color(tokens.text_muted)
                .whitespace_nowrap()
                .child(format!("{count} {host_word}")),
        )
        .into_any_element()
}

fn render_cards_grid(
    ws: &BsshWorkspace,
    items: &[&FleetItem],
    rank_map: &HashMap<Uuid, usize>,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mut grid = div().flex().flex_col().w_full().gap(px(10.0));
    for chunk in items.chunks(2) {
        let mut row = div().flex().flex_row().w_full().gap(px(10.0));
        for item in chunk {
            let rank = rank_map.get(&item.id).copied().unwrap_or(1);
            row = row.child(render_host_card(ws, item, rank, tokens, cx));
        }
        if chunk.len() == 1 {
            row = row.child(div().flex_1());
        }
        grid = grid.child(row);
    }
    grid.into_any_element()
}
