//! Remote SFTP browser pane with host selector, CRUD actions, and OS file drag-and-drop.

use bssh_gui_core::sftp::{RemoteSftpEntry, RemoteSftpSnapshot};
use gpui::{AnyElement, ClickEvent, Context, ExternalPaths, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, sculpted_card, section_eyebrow, tinted_button,
};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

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
    let entry_count = snap.entries.len();

    let selected_entry = ws
        .selected_remote_file
        .as_ref()
        .and_then(|sel| snap.entries.iter().find(|e| &e.path == sel).cloned());

    let mut body = div()
        .id("remote-files-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(10.0))
        .gap(px(2.0))
        .overflow_y_scroll()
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
    } else {
        for (idx, entry) in snap.entries.iter().enumerate() {
            let is_selected = ws
                .selected_remote_file
                .as_deref()
                .is_some_and(|p| p == entry.path);
            body = body.child(render_remote_row(idx, entry, is_selected, tokens, cx));
        }
    }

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
                                    this.sftp_mkdir_focused = false;
                                    cx.notify();
                                },
                            )),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(14.0))
                .py(px(7.0))
                .gap(px(10.0))
                .bg(tokens.tint(tokens.bg_base, 0.56))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(tokens.accent_steel)
                        .truncate()
                        .min_w_0()
                        .flex_1()
                        .child(cwd_display.clone()),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(tokens.text_muted)
                        .whitespace_nowrap()
                        .child(format!("{entry_count} items")),
                ),
        )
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
        .px(px(8.0))
        .py(px(6.5))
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
        .on_click(cx.listener(move |this, ev: &ClickEvent, _window, cx| {
            this.sftp_mkdir_focused = false;
            if ev.click_count() >= 2 {
                if is_dir {
                    this.core.remote_sftp.navigate_to(entry_path.clone());
                    this.selected_remote_file = None;
                } else {
                    let local_dir = this.core.local_files.cwd.clone();
                    this.core
                        .remote_sftp
                        .download_file(entry_path.clone(), local_dir);
                    this.push_toast(format!("Queued download: {entry_name}"));
                }
            } else {
                this.selected_remote_file = Some(entry_path.clone());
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
                .min_w_0()
                .pr(px(8.0))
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
                .w(px(86.0))
                .flex_shrink_0()
                .font_family(FONT_MONO)
                .text_size(px(10.0))
                .text_color(tokens.text_muted)
                .child(entry.permissions.clone()),
        )
        .child(
            div()
                .w(px(72.0))
                .flex_shrink_0()
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .text_color(tokens.text_secondary)
                .child(size_label),
        )
        .child(
            div()
                .w(px(116.0))
                .flex_shrink_0()
                .font_family(FONT_MONO)
                .text_size(px(10.0))
                .text_color(tokens.text_muted)
                .child(entry.modified.clone()),
        )
        .into_any_element()
}

fn render_remote_action_bar(
    ws: &BsshWorkspace,
    selected_entry: Option<&RemoteSftpEntry>,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mut bar = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(14.0))
        .py(px(7.0))
        .border_b_1()
        .border_color(tokens.border_subtle)
        .child(
            div().flex_1().min_w(px(120.0)).child(
                render_text_field(
                    "sftp-mkdir-input",
                    &ws.sftp_mkdir_field,
                    ws.sftp_mkdir_focused,
                    Some("folder"),
                    tokens,
                )
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.sftp_mkdir_focused = true;
                    cx.notify();
                })),
            ),
        )
        .child(
            ghost_button(
                "sftp-mkdir-create",
                "New Folder",
                tokens.text_primary,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, _window, cx| {
                let name = this.sftp_mkdir_field.value.trim().to_string();
                if !name.is_empty() {
                    this.core.remote_sftp.mkdir(name.clone());
                    this.sftp_mkdir_field.clear();
                    this.sftp_mkdir_focused = false;
                    this.push_toast(format!("Creating remote folder: {name}"));
                    cx.notify();
                }
            })),
        );

    if let Some(sel) = selected_entry {
        let sel_path = sel.path.clone();
        let sel_name = sel.name.clone();
        if !sel.is_dir {
            let dl_path = sel_path.clone();
            let dl_name = sel_name.clone();
            bar = bar.child(
                tinted_button(
                    "sftp-download-selected",
                    "Download",
                    tokens.accent_steel,
                    tokens,
                )
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    let local_dir = this.core.local_files.cwd.clone();
                    this.core
                        .remote_sftp
                        .download_file(dl_path.clone(), local_dir);
                    this.push_toast(format!("Queued download: {dl_name}"));
                    cx.notify();
                })),
            );
        }
        bar = bar.child(
            tinted_button("sftp-delete-selected", "Delete", tokens.status_err, tokens).on_click(
                cx.listener(move |this, _ev, _window, cx| {
                    this.core.remote_sftp.delete(sel_path.clone());
                    this.selected_remote_file = None;
                    this.push_toast(format!("Deleting remote entry: {sel_name}"));
                    cx.notify();
                }),
            ),
        );
    }

    bar.into_any_element()
}

use super::remote_connect::{centered_notice, render_disconnected_remote_pane};
