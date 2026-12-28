//! Configured inventory sources list with sync, edit, and inline remove confirmation.

use bssh_gui_core::app_core::SourceSummaryItem;
use bssh_gui_core::events::ToastLevel;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::helpers::{
    format_refresh_interval, populate_form_from_source, reset_source_form, source_kind_accent,
    source_kind_short, truncate_chars,
};
use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, pill_chip, tinted_button};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_sources_list(
    ws: &BsshWorkspace,
    summaries: &[SourceSummaryItem],
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mut list_col = div().flex().flex_col().gap(px(6.0));

    if summaries.is_empty() {
        list_col = list_col.child(
            div()
                .px(px(12.0))
                .py(px(10.0))
                .rounded(px(8.0))
                .bg(tokens.tint(tokens.bg_base, 0.48))
                .border_1()
                .border_color(tokens.border_subtle)
                .text_size(px(11.5))
                .text_color(tokens.text_muted)
                .child("No inventory sources configured yet. Enable a detected source above or add one below."),
        );
        return list_col.into_any_element();
    }

    for summary in summaries {
        let src = &summary.source;
        let src_id = src.id;
        let src_name = src.name.clone();
        let src_name_rm = src.name.clone();
        let src_for_edit = src.clone();
        let id_key = src_id.as_u128() as usize;
        let kind_accent = source_kind_accent(src.kind, tokens);
        let is_editing_row = ws.source_editing_id == Some(src_id);
        let is_syncing = summary.syncing;
        let pending_rm = ws
            .source_pending_remove
            .as_ref()
            .is_some_and(|(id, _)| *id == src_id);

        let host_label = if summary.host_count == 1 {
            "1 host".to_string()
        } else {
            format!("{} hosts", summary.host_count)
        };

        let sync_meta = if is_syncing {
            ("Syncing inventory…".to_string(), tokens.accent_sage)
        } else if let Some(err) = &src.last_sync_error {
            (
                format!("Error: {}", truncate_chars(err, 110)),
                tokens.status_err,
            )
        } else if let Some(ts) = src.last_sync_at {
            (
                format!("Synced {}", ts.format("%Y-%m-%d %H:%M UTC")),
                tokens.text_muted,
            )
        } else {
            ("Never synced".to_string(), tokens.text_muted)
        };

        let mut row = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(8.0))
            .bg(if is_editing_row {
                tokens.tint(tokens.accent_steel, 0.08)
            } else {
                tokens.tint(tokens.bg_base, 0.52)
            })
            .border_1()
            .border_color(if is_editing_row {
                tokens.tint(tokens.accent_steel, 0.42)
            } else if pending_rm {
                tokens.tint(tokens.status_err, 0.40)
            } else {
                tokens.border_subtle
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.0))
                                    .min_w_0()
                                    .child(pill_chip(
                                        source_kind_short(src.kind),
                                        kind_accent,
                                        tokens,
                                    ))
                                    .child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(tokens.text_primary)
                                            .truncate()
                                            .child(src.name.clone()),
                                    )
                                    .child(pill_chip(host_label, tokens.text_secondary, tokens))
                                    .when(summary.stale_count > 0, |el| {
                                        el.child(pill_chip(
                                            format!("{} stale", summary.stale_count),
                                            tokens.ai_amber,
                                            tokens,
                                        ))
                                    })
                                    .when(summary.refresh_interval_secs > 0, |el| {
                                        el.child(pill_chip(
                                            format_refresh_interval(summary.refresh_interval_secs),
                                            tokens.accent_steel,
                                            tokens,
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.0))
                                    .text_color(sync_meta.1)
                                    .truncate()
                                    .child(sync_meta.0),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(5.0))
                            .flex_shrink_0()
                            .child(
                                tinted_button(
                                    ("fleet-source-sync", id_key),
                                    if is_syncing { "Syncing…" } else { "Sync" },
                                    if is_syncing {
                                        tokens.text_muted
                                    } else {
                                        tokens.accent_sage
                                    },
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    move |this, _ev, _window, cx| {
                                        if is_syncing {
                                            return;
                                        }
                                        this.core.sync_source_async(src_id);
                                        this.push_toast(format!("Syncing '{src_name}'…"));
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                ghost_button(
                                    ("fleet-source-edit", id_key),
                                    "Edit",
                                    tokens.text_secondary,
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    move |this, _ev, _window, cx| {
                                        populate_form_from_source(this, &src_for_edit);
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                ghost_button(
                                    ("fleet-source-remove", id_key),
                                    "Remove",
                                    tokens.status_err,
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    move |this, _ev, _window, cx| {
                                        this.source_pending_remove =
                                            Some((src_id, src_name_rm.clone()));
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            );

        if pending_rm {
            let rm_label = src.name.clone();
            let rm_label_del = src.name.clone();
            row = row.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .pt(px(6.0))
                    .border_t_1()
                    .border_color(tokens.tint(tokens.status_err, 0.25))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .flex_1()
                            .min_w_0()
                            .child(icon("alert", 12.0, tokens.status_err))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(tokens.text_primary)
                                    .truncate()
                                    .child(format!("Remove '{}'?", src.name)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                ghost_button(
                                    ("fleet-source-rm-keep", id_key),
                                    "Keep hosts",
                                    tokens.text_primary,
                                    tokens,
                                )
                                .h(px(25.0))
                                .on_click(cx.listener(
                                    move |this, _ev, _window, cx| {
                                        match this.core.remove_source_with_options(src_id, false) {
                                            Ok(()) => {
                                                if this.source_editing_id == Some(src_id) {
                                                    reset_source_form(this);
                                                }
                                                this.source_pending_remove = None;
                                                if this.source_discover_open {
                                                    let _ = this.core.discover_local_sources();
                                                }
                                                this.push_toast(format!(
                                                    "Removed '{rm_label}' (hosts kept)"
                                                ));
                                            }
                                            Err(err) => {
                                                this.push_toast_with_level(
                                                    ToastLevel::Error,
                                                    format!("Remove failed: {err}"),
                                                );
                                            }
                                        }
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                tinted_button(
                                    ("fleet-source-rm-delete", id_key),
                                    "Remove + delete hosts",
                                    tokens.status_err,
                                    tokens,
                                )
                                .h(px(25.0))
                                .on_click(cx.listener(
                                    move |this, _ev, _window, cx| {
                                        match this.core.remove_source_with_options(src_id, true) {
                                            Ok(()) => {
                                                if this.source_editing_id == Some(src_id) {
                                                    reset_source_form(this);
                                                }
                                                this.source_pending_remove = None;
                                                if this.source_discover_open {
                                                    let _ = this.core.discover_local_sources();
                                                }
                                                this.push_toast(format!(
                                                    "Removed '{rm_label_del}' and its hosts"
                                                ));
                                            }
                                            Err(err) => {
                                                this.push_toast_with_level(
                                                    ToastLevel::Error,
                                                    format!("Remove failed: {err}"),
                                                );
                                            }
                                        }
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                ghost_button(
                                    ("fleet-source-rm-cancel", id_key),
                                    "Cancel",
                                    tokens.text_muted,
                                    tokens,
                                )
                                .h(px(25.0))
                                .on_click(cx.listener(
                                    |this, _ev, _window, cx| {
                                        this.source_pending_remove = None;
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            );
        }

        list_col = list_col.child(row);
    }

    list_col.into_any_element()
}
