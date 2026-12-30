//! Remote SFTP browser pane with host selector, breadcrumbs, filter, CRUD actions,
//! inline rename, confirmed delete, and OS file drag-and-drop.

use std::sync::Arc;

use bssh_gui_core::sftp::{RemoteSftpEntry, RemoteSftpSnapshot};
use gpui::{
    AnyElement, ClickEvent, Context, ExternalPaths, FontWeight, div, prelude::*, px, uniform_list,
};

use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, pill_chip, sculpted_card, section_eyebrow};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

use super::remote_connect::{centered_notice, render_disconnected_remote_pane};
use super::remote_toolbar::{clear_sftp_focus, render_remote_action_bar, render_remote_path_bar};
use super::{error_banner, file_table_header, format_bytes, nav_chip};

/// Renders the right-hand remote SFTP pane (host selector when disconnected, live browser when connected).
pub(super) fn render_remote_sftp_pane(
    ws: &BsshWorkspace,
    snap: &RemoteSftpSnapshot,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    if snap.connected_host_id.is_some() {
        render_connected_remote_pane(ws, snap, tokens, cx)
    } else {
        render_disconnected_remote_pane(ws, snap, tokens, cx)
    }
}

fn render_connected_remote_pane(
    ws: &BsshWorkspace,
    snap: &RemoteSftpSnapshot,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let drop_bg = tokens.tint(tokens.accent_sage, 0.08);
    let drop_border = tokens.accent_sage;
    let host_label = snap
        .connected_label
        .clone()
        .unwrap_or_else(|| "Remote Host".to_string());
    let cwd_display = snap.cwd.clone();
    let filter_q = ws.sftp_filter_field.value.trim().to_ascii_lowercase();

    let visible_entries: Arc<Vec<RemoteSftpEntry>> = Arc::new(
        snap.entries
            .iter()
            .filter(|e| filter_q.is_empty() || e.name.to_ascii_lowercase().contains(&filter_q))
            .cloned()
            .collect(),
    );
    let entry_count = visible_entries.len();

    let selected_entry = ws
        .selected_remote_file
        .as_ref()
        .and_then(|sel| snap.entries.iter().find(|e| &e.path == sel).cloned());

    let mut body = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(10.0))
        .gap(px(2.0))
        .overflow_hidden()
        .child(file_table_header(tokens));

    if let Some(ref err_msg) = snap.last_error {
        body = body.child(error_banner(err_msg, tokens));
    }

    if snap.loading && snap.entries.is_empty() {
        body = body.child(centered_notice(
            "refresh",
            "Listing remote directory…",
            tokens.accent_steel,
            tokens,
        ));
    } else if snap.entries.is_empty() {
        body = body.child(centered_notice(
            "folder-open",
            "Remote directory is empty.",
            tokens.text_muted,
            tokens,
        ));
    } else if visible_entries.is_empty() {
        body = body.child(centered_notice(
            "search",
            "No remote entries match the filter.",
            tokens.text_muted,
            tokens,
        ));
    } else {
        let tokens_copy = *tokens;
        let entries_ref = Arc::clone(&visible_entries);
        let list = uniform_list(
            "remote-files-scroll",
            entry_count,
            cx.processor(move |ws, range: std::ops::Range<usize>, _window, cx| {
                let mut rows = Vec::with_capacity(range.len());
                for idx in range {
                    let Some(entry) = entries_ref.get(idx) else {
                        continue;
                    };
                    let is_selected = ws
                        .selected_remote_file
                        .as_deref()
                        .is_some_and(|p| p == entry.path);
                    rows.push(
                        div()
                            .h(px(32.0))
                            .pb(px(2.0))
                            .w_full()
                            .child(render_remote_row(idx, entry, is_selected, &tokens_copy, cx)),
                    );
                }
                rows
            }),
        )
        .flex_1()
        .min_h_0()
        .w_full();
        body = body.child(list);
    }

    let path_bar = render_remote_path_bar(ws, &cwd_display, entry_count, tokens, cx);
    let action_bar = render_remote_action_bar(ws, selected_entry.as_ref(), tokens, cx);

    sculpted_card(tokens)
        .id("remote-sftp-drop-zone")
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .drag_over::<ExternalPaths>(move |style, _paths, _window, _cx| {
            style.bg(drop_bg).border_color(drop_border)
        })
        .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, _window, cx| {
            let mut uploaded = 0usize;
            for path in paths.paths() {
                if !path.is_dir() {
                    this.core.remote_sftp.upload_file(path.clone(), None);
                    uploaded += 1;
                }
            }
            if uploaded > 0 {
                this.push_toast(format!("Queued {uploaded} dropped file(s) for SFTP upload"));
                cx.notify();
            }
        }))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(14.0))
                .py(px(10.0))
                .gap(px(8.0))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .min_w_0()
                        .child(icon("globe", 14.0, tokens.accent_steel))
                        .child(section_eyebrow("REMOTE SFTP", tokens))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_primary)
                                .truncate()
                                .child(host_label),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(if snap.loading {
                            pill_chip("Syncing…", tokens.ai_amber, tokens)
                        } else {
                            pill_chip("Connected", tokens.status_ok, tokens)
                        })
                        .child(
                            nav_chip("remote-files-up", "arrow-up", Some("Up"), tokens).on_click(
                                cx.listener(|this, _ev, _window, cx| {
                                    this.core.remote_sftp.navigate_up();
                                    this.selected_remote_file = None;
                                    this.sftp_rename_target = None;
                                    clear_sftp_focus(this);
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            nav_chip("remote-files-refresh", "refresh", None, tokens).on_click(
                                cx.listener(|this, _ev, _window, cx| {
                                    this.core.remote_sftp.refresh();
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            ghost_button(
                                "sftp-disconnect",
                                "Disconnect",
                                tokens.text_muted,
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, _window, cx| {
                                    this.core.remote_sftp.disconnect();
                                    this.selected_remote_file = None;
                                    this.sftp_rename_target = None;
                                    clear_sftp_focus(this);
                                    cx.notify();
                                },
                            )),
                        ),
                ),
        )
        .child(path_bar)
        .child(action_bar)
        .child(body)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .px(px(14.0))
                .py(px(6.0))
                .border_t_1()
                .border_color(tokens.border_subtle)
                .bg(tokens.tint(tokens.bg_base, 0.45))
                .child(icon("upload", 11.5, tokens.text_muted))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child(format!("Drop files here to upload into {cwd_display}")),
                ),
        )
        .into_any_element()
}

fn render_remote_row(
    idx: usize,
    entry: &RemoteSftpEntry,
    is_selected: bool,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let is_dir = entry.is_dir;
    let entry_path = entry.path.clone();
    let entry_name = entry.name.clone();
    let hover_wash = tokens.hover_wash();
    let size_label = if is_dir {
        "—".to_string()
    } else {
        format_bytes(entry.size)
    };

    div()
        .id(("remote-file-row", idx))
        .flex()
        .flex_row()
        .items_center()
        .h_full()
        .w_full()
        .px(px(8.0))
        .gap(px(6.0))
        .rounded(px(7.0))
        .bg(if is_selected {
            tokens.tint(tokens.accent_steel, 0.14)
        } else {
            tokens.tint(tokens.bg_base, 0.0)
        })
        .border_1()
        .border_color(if is_selected {
            tokens.tint(tokens.accent_steel, 0.38)
        } else {
            tokens.tint(tokens.border_subtle, 0.0)
        })
        .cursor_pointer()
        .hover(move |s| s.bg(hover_wash))
        .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
            clear_sftp_focus(this);
            window.focus(&this.focus_handle, cx);
            if ev.click_count() >= 2 {
                if is_dir {
                    this.core.remote_sftp.navigate_to(entry_path.clone());
                    this.sftp_path_field.set_value(entry_path.clone());
                    this.selected_remote_file = None;
                    this.sftp_rename_target = None;
                } else {
                    let local_dir = this.core.local_files.cwd.clone();
                    this.core
                        .remote_sftp
                        .download_file(entry_path.clone(), local_dir);
                    this.push_toast(format!("Queued download: {entry_name}"));
                }
            } else {
                this.selected_remote_file = Some(entry_path.clone());
                if this.sftp_rename_target.as_deref() != Some(entry_path.as_str()) {
                    this.sftp_rename_target = None;
                }
            }
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .flex_1()
                .min_w(px(110.0))
                .child(icon(
                    if is_dir { "folder" } else { "file" },
                    13.5,
                    if is_dir {
                        tokens.accent_steel
                    } else if is_selected {
                        tokens.accent_sage
                    } else {
                        tokens.text_muted
                    },
                ))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.5))
                        .font_weight(if is_dir || is_selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if is_dir || is_selected {
                            tokens.text_primary
                        } else {
                            tokens.text_secondary
                        })
                        .truncate()
                        .child(if is_dir {
                            format!("{}/", entry.name)
                        } else {
                            entry.name.clone()
                        }),
                ),
        )
        .child(
            div()
                .w(px(74.0))
                .flex_shrink_0()
                .font_family(FONT_MONO)
                .text_size(px(10.0))
                .text_color(tokens.text_muted)
                .truncate()
                .child(entry.permissions.clone()),
        )
        .child(
            div()
                .w(px(66.0))
                .flex_shrink_0()
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .text_color(tokens.text_secondary)
                .text_right()
                .child(size_label),
        )
        .child(
            div()
                .w(px(108.0))
                .flex_shrink_0()
                .font_family(FONT_MONO)
                .text_size(px(10.0))
                .text_color(tokens.text_muted)
                .text_right()
                .truncate()
                .child(entry.modified.clone()),
        )
        .into_any_element()
}
