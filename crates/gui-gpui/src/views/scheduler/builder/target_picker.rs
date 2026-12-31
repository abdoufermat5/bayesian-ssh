//! Interactive Fleet host, tag, group, and snippet pickers for the Job Builder.

use std::collections::BTreeSet;

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::super::state::{SchedulerField, TargetKind};
use super::helpers::{field_row, select_chip};
use crate::app::BsshWorkspace;
use crate::components::badges::status_dot;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

/// Renders the interactive target picker matched to the chosen `TargetKind`.
pub(super) fn render_target_detail(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let st = &ws.scheduler;
    match st.target_kind {
        TargetKind::WorkspaceLocal => div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(7.0))
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(7.0))
            .bg(tokens.tint(tokens.text_primary, 0.025))
            .border_1()
            .border_color(tokens.border_subtle)
            .text_size(px(11.0))
            .text_color(tokens.text_secondary)
            .child(icon("cpu", 13.0, tokens.text_muted))
            .child("Runs locally inside the active workspace without opening remote SSH sessions.")
            .into_any_element(),

        TargetKind::AllHosts => {
            let ssh_hosts: Vec<_> = ws
                .core
                .fleet
                .iter()
                .filter(|h| !h.stale && h.has_ssh_host)
                .collect();
            let prod_count = ssh_hosts.iter().filter(|h| h.is_prod).count();
            let total_ssh = ssh_hosts.len();

            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(7.0))
                .bg(tokens.tint(tokens.accent_steel, 0.07))
                .border_1()
                .border_color(tokens.tint(tokens.accent_steel, 0.24))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(7.0))
                        .text_size(px(11.0))
                        .text_color(tokens.text_primary)
                        .child(icon("server", 13.0, tokens.accent_steel))
                        .child(if total_ssh == 0 {
                            "No active SSH hosts in this workspace yet.".to_string()
                        } else if prod_count > 0 {
                            format!(
                                "Targets {total_ssh} active SSH hosts ({prod_count} marked production)"
                            )
                        } else {
                            format!("Targets all {total_ssh} active SSH hosts in this workspace")
                        }),
                )
                .when(prod_count > 0 && !st.allow_prod, |el| {
                    el.child(
                        div()
                            .text_size(px(10.5))
                            .text_color(tokens.ai_amber)
                            .whitespace_nowrap()
                            .child("Prod hosts skipped unless allowed below"),
                    )
                })
                .into_any_element()
        }

        TargetKind::Tag => render_tag_picker(ws, tokens, cx),
        TargetKind::Group => render_group_picker(ws, tokens, cx),
        TargetKind::Host => render_host_picker(ws, tokens, cx),
    }
}

fn render_tag_picker(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let st = &ws.scheduler;
    let tags: BTreeSet<String> = ws
        .core
        .fleet
        .iter()
        .flat_map(|h| h.tags.iter().cloned())
        .collect();
    let current = st.target_value_field.value.trim();

    let mut container = div().flex().flex_col().gap(px(8.0));

    if !tags.is_empty() {
        let mut chip_row = div().flex().flex_row().flex_wrap().gap(px(5.0));
        for (idx, tag) in tags.into_iter().enumerate() {
            let active = current.eq_ignore_ascii_case(&tag);
            let tag_val = tag.clone();
            chip_row = chip_row.child(
                select_chip(
                    ("sched-pick-tag", idx),
                    format!("#{tag}"),
                    active,
                    tokens.accent_sage,
                    tokens,
                )
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.scheduler.target_value_field.set_value(tag_val.clone());
                    this.scheduler.form_error = None;
                    cx.notify();
                })),
            );
        }
        container = container.child(chip_row);
    }

    container
        .child(field_row(
            "sched-target-val",
            "Tag Name",
            &st.target_value_field,
            st.active_field == Some(SchedulerField::TargetValue),
            SchedulerField::TargetValue,
            Some("server"),
            tokens,
            cx,
        ))
        .into_any_element()
}

fn render_group_picker(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let st = &ws.scheduler;
    let mut groups = BTreeSet::new();
    for host in &ws.core.fleet {
        if let Some(src) = host.source_name.as_deref().filter(|s| !s.trim().is_empty()) {
            groups.insert(src.to_string());
        }
        if !host.source_kind.trim().is_empty() {
            groups.insert(host.source_kind.clone());
        }
    }
    let current = st.target_value_field.value.trim();

    let mut container = div().flex().flex_col().gap(px(8.0));

    if !groups.is_empty() {
        let mut chip_row = div().flex().flex_row().flex_wrap().gap(px(5.0));
        for (idx, group) in groups.into_iter().enumerate() {
            let active = current.eq_ignore_ascii_case(&group);
            let grp_val = group.clone();
            chip_row = chip_row.child(
                select_chip(
                    ("sched-pick-group", idx),
                    group,
                    active,
                    tokens.accent_steel,
                    tokens,
                )
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.scheduler.target_value_field.set_value(grp_val.clone());
                    this.scheduler.form_error = None;
                    cx.notify();
                })),
            );
        }
        container = container.child(chip_row);
    }

    container
        .child(field_row(
            "sched-target-val",
            "Group or Source Name",
            &st.target_value_field,
            st.active_field == Some(SchedulerField::TargetValue),
            SchedulerField::TargetValue,
            Some("folder"),
            tokens,
            cx,
        ))
        .into_any_element()
}

fn render_host_picker(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let st = &ws.scheduler;
    let hosts: Vec<_> = ws
        .core
        .fleet
        .iter()
        .filter(|h| !h.stale && h.has_ssh_host)
        .collect();

    if hosts.is_empty() {
        return div()
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(7.0))
            .bg(tokens.tint(tokens.ai_amber, 0.08))
            .border_1()
            .border_color(tokens.tint(tokens.ai_amber, 0.28))
            .text_size(px(11.0))
            .text_color(tokens.ai_amber)
            .child("No active SSH hosts found in Fleet yet. Add hosts in Fleet first.")
            .into_any_element();
    }

    let selected_count = st.selected_host_ids.len();
    let hover_wash = tokens.hover_wash();
    let mut grid = div().flex().flex_row().flex_wrap().gap(px(6.0));

    for (idx, host) in hosts.into_iter().enumerate() {
        let host_id = host.id;
        let selected = st.selected_host_ids.contains(&host_id);
        let host_name = host.name.clone();
        let host_uri = host.host_uri.clone();
        let is_prod = host.is_prod;
        let online = host.online;

        grid = grid.child(
            div()
                .id(("sched-pick-host", idx))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(7.0))
                .px(px(9.5))
                .py(px(6.0))
                .rounded(px(7.0))
                .bg(if selected {
                    tokens.tint(tokens.accent_sage, 0.14)
                } else {
                    tokens.tint(tokens.text_primary, 0.025)
                })
                .border_1()
                .border_color(if selected {
                    tokens.tint(tokens.accent_sage, 0.48)
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .when(!selected, |el| el.hover(move |s| s.bg(hover_wash)))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.scheduler.toggle_selected_host(host_id);
                    cx.notify();
                }))
                .child(status_dot(
                    if selected {
                        tokens.accent_sage
                    } else if online {
                        tokens.status_ok
                    } else {
                        tokens.text_muted
                    },
                    5.5,
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(if selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if selected {
                                    tokens.text_primary
                                } else {
                                    tokens.text_secondary
                                })
                                .child(host_name),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(9.5))
                                .text_color(tokens.text_muted)
                                .child(host_uri),
                        ),
                )
                .when(is_prod, |el| {
                    el.child(
                        div()
                            .px(px(4.5))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(tokens.tint(tokens.status_err, 0.12))
                            .font_family(FONT_MONO)
                            .text_size(px(9.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tokens.status_err)
                            .child("PROD"),
                    )
                })
                .when(selected, |el| {
                    el.child(icon("check", 12.0, tokens.accent_sage))
                }),
        );
    }

    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child(if selected_count == 0 {
                            "Click hosts below to include them in this job:".to_string()
                        } else if selected_count == 1 {
                            "1 host selected".to_string()
                        } else {
                            format!("{selected_count} hosts selected")
                        }),
                )
                .when(selected_count > 0, |el| {
                    el.child(
                        div()
                            .id("sched-clear-hosts")
                            .text_size(px(10.5))
                            .text_color(tokens.text_secondary)
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _ev, _window, cx| {
                                this.scheduler.selected_host_ids.clear();
                                cx.notify();
                            }))
                            .child("Clear selection"),
                    )
                }),
        )
        .child(grid)
        .into_any_element()
}

/// Renders the interactive saved snippet selector when `ActionKind::Snippet` is chosen.
pub(super) fn render_snippet_picker(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    if ws.core.snippets.is_empty() {
        return div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(7.0))
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(7.0))
            .bg(tokens.tint(tokens.ai_amber, 0.08))
            .border_1()
            .border_color(tokens.tint(tokens.ai_amber, 0.28))
            .text_size(px(11.0))
            .text_color(tokens.ai_amber)
            .child(icon("alert", 13.0, tokens.ai_amber))
            .child("No saved snippets in this workspace yet. Create one in Snippets first.")
            .into_any_element();
    }

    let mut row = div().flex().flex_row().flex_wrap().gap(px(5.0));
    for (idx, snip) in ws.core.snippets.iter().enumerate() {
        let sid = snip.id;
        let active = ws.scheduler.selected_snippet_id == Some(sid);
        row = row.child(
            select_chip(
                ("sched-snip", idx),
                snip.name.clone(),
                active,
                tokens.accent_sage,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                this.scheduler.snippet_index = idx;
                this.scheduler.selected_snippet_id = Some(sid);
                this.scheduler.form_error = None;
                cx.notify();
            })),
        );
    }

    div()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(
            div()
                .text_size(px(10.5))
                .text_color(tokens.text_muted)
                .child("Choose a saved snippet to execute:"),
        )
        .child(row)
        .into_any_element()
}
