//! 2-column host cards grid, collapsible grouped tree view, and honest empty states for Fleet.

use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};

use bssh_gui_core::app_core::FleetItem;
use gpui::{AnyElement, ClipboardItem, Context, FontWeight, Rgba, div, prelude::*, px};
use uuid::Uuid;

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, icon_button, pill_chip, pqc_badge, primary_cta_button, sculpted_card,
    source_badge, status_dot,
};
use crate::components::overlays::PendingConfirmAction;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn matches_source_filter(item: &FleetItem, filter: &str) -> bool {
    let src = item.source_kind.to_ascii_lowercase();
    let provider = item
        .provider_meta
        .as_ref()
        .and_then(|m| m.provider.as_deref())
        .unwrap_or("")
        .to_ascii_lowercase();
    let uri = item.host_uri.to_ascii_lowercase();
    let console = item
        .console_uri
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let f = filter.to_ascii_lowercase();
    match f.as_str() {
        "ssh" => {
            src.contains("ssh")
                || src.contains("saved")
                || provider.contains("ssh")
                || (item.source_id.is_none() && uri.starts_with("ssh://"))
        }
        "pve" => {
            src.contains("pve")
                || src.contains("proxmox")
                || provider.contains("pve")
                || provider.contains("proxmox")
                || uri.starts_with("pve://")
                || console.starts_with("pve://")
        }
        "vsphere" => {
            src.contains("vsphere")
                || src.contains("vmware")
                || provider.contains("vsphere")
                || provider.contains("vmware")
                || provider.contains("vcenter")
                || provider.contains("esxi")
                || uri.starts_with("vsphere://")
                || console.starts_with("vsphere://")
        }
        "cloud" => is_cloud_provider(&src, &provider, &uri, &console),
        "k8s" => {
            src.contains("k8s")
                || src.contains("kubernetes")
                || provider.contains("k8s")
                || provider.contains("kubernetes")
                || uri.starts_with("k8s://")
                || console.starts_with("k8s://")
        }
        "docker" => {
            src.contains("docker")
                || provider.contains("docker")
                || provider.contains("podman")
                || uri.starts_with("docker://")
                || console.starts_with("docker://")
        }
        "tailscale" => src.contains("tailscale") || provider.contains("tailscale"),
        "ssm" => {
            src.contains("ssm")
                || src.contains("aws")
                || provider.contains("aws")
                || provider.contains("ec2")
                || uri.starts_with("ssm://")
                || console.starts_with("ssm://")
        }
        _ => src.contains(&f) || provider.contains(&f) || uri.contains(&f),
    }
}

fn is_cloud_provider(src: &str, provider: &str, uri: &str, console: &str) -> bool {
    let matches = |s: &str| {
        s.contains("aws")
            || s.contains("ssm")
            || s.contains("ec2")
            || s.contains("gcp")
            || s.contains("gce")
            || s.contains("azure")
            || s.contains("hetzner")
            || s.contains("hcloud")
            || s.contains("digitalocean")
            || s == "do"
    };
    matches(src)
        || matches(provider)
        || uri.starts_with("ssm://")
        || uri.starts_with("gcp://")
        || uri.starts_with("iap://")
        || uri.starts_with("azure://")
        || uri.starts_with("az://")
        || console.starts_with("ssm://")
}

fn stable_hash(key: &str) -> usize {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish() as usize
}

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
        .when(is_dimmed, |el| el.opacity(0.72))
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
