//! Scrollable hosts, actions, and workspaces list inside the Spotlight command palette.

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::model::{SpotlightEntry, execute_spotlight_entry, filtered_actions, filtered_jumps};
use crate::app::BsshWorkspace;
use crate::components::badges::{
    key_cap, pqc_badge, primary_cta_button, section_eyebrow, source_badge,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_spotlight_list(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let raw_query = &ws.spotlight_field.value;
    let query_lc = raw_query.trim().to_ascii_lowercase();
    let items = ws.core.spotlight_filter(raw_query, ws.spotlight_pq_only);
    let visible_actions = filtered_actions(ws, &query_lc);
    let visible_jumps = filtered_jumps(ws, &query_lc);

    let total_entries = items.len() + visible_actions.len() + visible_jumps.len();
    let selected_flat_idx = if total_entries == 0 {
        usize::MAX
    } else {
        ws.spotlight_selected_index.min(total_entries - 1)
    };
    let hover_wash = tokens.hover_wash();
    let active_bg = tokens.dock_active_bg();
    let transparent_bg = tokens.tint(tokens.bg_base, 0.0);
    let transparent_border = tokens.tint(tokens.border_subtle, 0.0);

    let mut list = div()
        .id("spotlight-list-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(10.0))
        .gap(px(4.0))
        .overflow_y_scroll();

    let mut flat_idx = 0usize;

    // ── SAVED HOSTS ───────────────────────────────────────────────────────
    list = list.child(
        div()
            .px(px(6.0))
            .pb(px(4.0))
            .child(section_eyebrow("SAVED HOSTS", tokens)),
    );

    if items.is_empty() {
        let mut empty = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .px(px(12.0))
            .py(px(12.0))
            .rounded(px(8.0))
            .bg(tokens.bg_surface)
            .border_1()
            .border_color(tokens.border_subtle)
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(tokens.text_muted)
                    .child(if ws.core.fleet.is_empty() {
                        "No saved SSH connections yet."
                    } else {
                        "No matching hosts for the current query."
                    }),
            );
        if ws.core.fleet.is_empty() {
            empty = empty.child(
                primary_cta_button("spotlight-add-first-host", "Add Host", tokens).on_click(
                    cx.listener(|this, _ev, window, cx| {
                        this.open_add_host_modal();
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    }),
                ),
            );
        }
        list = list.child(empty);
    } else {
        for (idx, item) in items.iter().enumerate() {
            let is_selected = flat_idx == selected_flat_idx;
            flat_idx += 1;

            let host_name = item.name.clone();
            let host_id = item.id;
            let latency_label = item
                .latency_ms
                .map(|ms| format!("{ms} ms"))
                .unwrap_or_else(|| "--".to_string());
            list = list.child(
                div()
                    .id(("spotlight-item", idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(10.0))
                    .py(px(7.5))
                    .rounded(px(8.0))
                    .bg(if is_selected {
                        active_bg
                    } else {
                        transparent_bg
                    })
                    .border_1()
                    .border_color(if is_selected {
                        tokens.accent_sage
                    } else {
                        transparent_border
                    })
                    .cursor_pointer()
                    .hover(move |s| if is_selected { s } else { s.bg(hover_wash) })
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        execute_spotlight_entry(
                            this,
                            SpotlightEntry::Host {
                                id: host_id,
                                name: host_name.clone(),
                            },
                            window,
                            cx,
                        );
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .min_w_0()
                            .child(icon("server", 13.0, tokens.accent_sage))
                            .child(source_badge(&item.source_kind, tokens))
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(tokens.text_primary)
                                    .whitespace_nowrap()
                                    .child(item.name.clone()),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(11.0))
                                    .text_color(tokens.text_muted)
                                    .truncate()
                                    .child(item.host_uri.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.5))
                                    .text_color(tokens.text_muted)
                                    .child(latency_label),
                            )
                            .child(pqc_badge(&item.pqc, tokens)),
                    ),
            );
        }
    }

    // ── ACTIONS ───────────────────────────────────────────────────────────
    if !visible_actions.is_empty() {
        list = list.child(
            div()
                .px(px(6.0))
                .pt(px(10.0))
                .pb(px(4.0))
                .child(section_eyebrow("ACTIONS", tokens)),
        );
        for (idx, spec) in visible_actions.into_iter().enumerate() {
            let is_selected = flat_idx == selected_flat_idx;
            flat_idx += 1;
            let act = spec.action;

            list = list.child(
                div()
                    .id(("spotlight-action", idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(7.0))
                    .bg(if is_selected {
                        active_bg
                    } else {
                        transparent_bg
                    })
                    .border_1()
                    .border_color(if is_selected {
                        tokens.accent_sage
                    } else {
                        transparent_border
                    })
                    .cursor_pointer()
                    .hover(move |s| if is_selected { s } else { s.bg(hover_wash) })
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        execute_spotlight_entry(this, SpotlightEntry::Action(act), window, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(icon(spec.icon_name, 13.0, tokens.accent_sage))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(tokens.text_primary)
                                    .child(spec.label),
                            ),
                    )
                    .child(key_cap(spec.hint, tokens)),
            );
        }
    }

    // ── WORKSPACES ────────────────────────────────────────────────────────
    if !visible_jumps.is_empty() {
        list = list.child(
            div()
                .px(px(6.0))
                .pt(px(10.0))
                .pb(px(4.0))
                .child(section_eyebrow("WORKSPACES", tokens)),
        );
        for (idx, spec) in visible_jumps.into_iter().enumerate() {
            let is_selected = flat_idx == selected_flat_idx;
            flat_idx += 1;
            let mode = spec.mode;

            list = list.child(
                div()
                    .id(("spotlight-jump", idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(7.0))
                    .bg(if is_selected {
                        active_bg
                    } else {
                        transparent_bg
                    })
                    .border_1()
                    .border_color(if is_selected {
                        tokens.accent_sage
                    } else {
                        transparent_border
                    })
                    .cursor_pointer()
                    .hover(move |s| if is_selected { s } else { s.bg(hover_wash) })
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        execute_spotlight_entry(this, SpotlightEntry::Workspace(mode), window, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(icon(spec.icon_name, 13.0, tokens.text_muted))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(if is_selected {
                                        tokens.text_primary
                                    } else {
                                        tokens.text_secondary
                                    })
                                    .child(spec.label),
                            ),
                    )
                    .child(key_cap(spec.shortcut, tokens)),
            );
        }
    }

    list.into_any_element()
}
