//! Local workstation filesystem browser pane for the dual-pane Files & SFTP view.

use bssh_gui_core::sftp::RemoteSftpSnapshot;
use gpui::{AnyElement, ClickEvent, Context, FontWeight, div, prelude::*, px, uniform_list};

use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, sculpted_card, section_eyebrow, tinted_button};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

use super::{file_table_header, format_bytes};

/// Renders the left-hand local workstation file browser pane.
pub(super) fn render_local_browser_pane(
    ws: &BsshWorkspace,
    sftp_snap: &RemoteSftpSnapshot,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let browser = &ws.core.local_files;
    let cwd_display = browser.cwd.display().to_string();
    let show_hidden = browser.show_hidden;
    let entry_count = browser.entries.len();
    let hover_wash = tokens.hover_wash();
    let remote_connected = sftp_snap.connected_host_id.is_some();

    let selected_entry = ws.selected_local_file.as_ref().and_then(|sel| {
        browser
            .entries
            .iter()
            .find(|entry| &entry.path == sel)
            .cloned()
    });

    let mut body = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(10.0))
        .gap(px(2.0))
        .overflow_hidden()
        .child(file_table_header(tokens));

    if let Some(ref err_msg) = browser.last_error {
        body = body.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .m(px(6.0))
                .p(px(12.0))
                .rounded(px(9.0))
                .bg(tokens.tint(tokens.status_err, 0.10))
                .border_1()
                .border_color(tokens.tint(tokens.status_err, 0.32))
                .child(icon("alert", 15.0, tokens.status_err))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.status_err)
                                .child("Unable to read directory"),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.5))
                                .text_color(tokens.text_secondary)
                                .child(err_msg.clone()),
                        ),
                ),
        );
    } else if browser.entries.is_empty() {
        body = body.child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .items_center()
                .justify_center()
                .py(px(36.0))
                .gap(px(8.0))
                .child(icon("folder-open", 20.0, tokens.text_muted))
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(tokens.text_muted)
                        .text_center()
                        .child(if show_hidden {
                            "This directory is empty."
                        } else {
                            "No visible files in this directory."
                        }),
                ),
        );
    } else {
        let tokens_copy = *tokens;
        let list = uniform_list(
            "local-files-scroll",
            entry_count,
            cx.processor(move |ws, range: std::ops::Range<usize>, _window, cx| {
                let mut rows = Vec::with_capacity(range.len());
                for idx in range {
                    let Some(entry) = ws.core.local_files.entries.get(idx) else {
                        continue;
                    };
                    let is_dir = entry.is_dir;
                    let entry_path = entry.path.clone();
                    let entry_name = entry.name.clone();
                    let is_selected = ws
                        .selected_local_file
                        .as_ref()
                        .is_some_and(|p| p == &entry.path);
                    let size_label = if is_dir {
                        "—".to_string()
                    } else {
                        format_bytes(entry.size_bytes)
                    };

                    rows.push(
                        div().h(px(32.0)).pb(px(2.0)).w_full().child(
                            div()
                                .id(("local-file-row", idx))
                                .flex()
                                .flex_row()
                                .items_center()
                                .h_full()
                                .w_full()
                                .px(px(8.0))
                                .gap(px(6.0))
                                .rounded(px(7.0))
                                .bg(if is_selected {
                                    tokens_copy.tint(tokens_copy.accent_sage, 0.12)
                                } else {
                                    tokens_copy.tint(tokens_copy.bg_base, 0.0)
                                })
                                .border_1()
                                .border_color(if is_selected {
                                    tokens_copy.tint(tokens_copy.accent_sage, 0.36)
                                } else {
                                    tokens_copy.tint(tokens_copy.border_subtle, 0.0)
                                })
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_wash))
                                .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                                    this.sftp_mkdir_focused = false;
                                    window.focus(&this.focus_handle, cx);
                                    if ev.click_count() >= 2 {
                                        if is_dir {
                                            this.core.local_files.navigate_to(entry_path.clone());
                                            this.selected_local_file = None;
                                        } else if remote_connected {
                                            this.core
                                                .remote_sftp
                                                .upload_file(entry_path.clone(), None);
                                            this.push_toast(format!("Queued upload: {entry_name}"));
                                        }
                                    } else {
                                        this.selected_local_file = Some(entry_path.clone());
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
                                                tokens_copy.accent_steel
                                            } else if is_selected {
                                                tokens_copy.accent_sage
                                            } else {
                                                tokens_copy.text_muted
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
                                                    tokens_copy.text_primary
                                                } else {
                                                    tokens_copy.text_secondary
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
                                        .text_color(tokens_copy.text_muted)
                                        .truncate()
                                        .child(entry.mode_str.clone()),
                                )
                                .child(
                                    div()
                                        .w(px(66.0))
                                        .flex_shrink_0()
                                        .font_family(FONT_MONO)
                                        .text_size(px(10.5))
                                        .text_color(tokens_copy.text_secondary)
                                        .text_right()
                                        .child(size_label),
                                )
                                .child(
                                    div()
                                        .w(px(108.0))
                                        .flex_shrink_0()
                                        .font_family(FONT_MONO)
                                        .text_size(px(10.0))
                                        .text_color(tokens_copy.text_muted)
                                        .text_right()
                                        .truncate()
                                        .child(entry.modified.clone()),
                                ),
                        ),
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

    let mut header_actions = div().flex().flex_row().items_center().gap(px(6.0));

    if let Some(ref sel) = selected_entry {
        if sel.is_dir {
            let dir_path = sel.path.clone();
            header_actions = header_actions.child(
                ghost_button("local-open-dir", "Open", tokens.accent_steel, tokens).on_click(
                    cx.listener(move |this, _ev, _window, cx| {
                        this.core.local_files.navigate_to(dir_path.clone());
                        this.selected_local_file = None;
                        cx.notify();
                    }),
                ),
            );
        } else if remote_connected {
            let file_path = sel.path.clone();
            let file_name = sel.name.clone();
            header_actions = header_actions.child(
                tinted_button(
                    "local-upload-selected",
                    "Upload →",
                    tokens.accent_sage,
                    tokens,
                )
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.core.remote_sftp.upload_file(file_path.clone(), None);
                    this.push_toast(format!("Queued upload: {file_name}"));
                    cx.notify();
                })),
            );
        }
    }

    header_actions = header_actions
        .child(
            div()
                .id("local-files-up")
                .flex()
                .items_center()
                .gap(px(5.0))
                .px(px(8.0))
                .py(px(4.5))
                .rounded(px(7.0))
                .bg(tokens.tint(tokens.text_primary, 0.05))
                .border_1()
                .border_color(tokens.border_subtle)
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.core.local_files.navigate_up();
                    this.selected_local_file = None;
                    cx.notify();
                }))
                .child(icon("arrow-up", 12.0, tokens.text_secondary))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_secondary)
                        .child("Up"),
                ),
        )
        .child(
            div()
                .id("local-files-hidden")
                .flex()
                .items_center()
                .gap(px(5.0))
                .px(px(8.0))
                .py(px(4.5))
                .rounded(px(7.0))
                .bg(if show_hidden {
                    tokens.tint(tokens.accent_sage, 0.14)
                } else {
                    tokens.tint(tokens.text_primary, 0.05)
                })
                .border_1()
                .border_color(if show_hidden {
                    tokens.tint(tokens.accent_sage, 0.36)
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.core.local_files.toggle_hidden();
                    cx.notify();
                }))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if show_hidden {
                            tokens.accent_sage
                        } else {
                            tokens.text_secondary
                        })
                        .child("Hidden"),
                ),
        )
        .child(
            div()
                .id("local-files-refresh")
                .flex()
                .items_center()
                .justify_center()
                .w(px(28.0))
                .h(px(26.0))
                .rounded(px(7.0))
                .bg(tokens.tint(tokens.text_primary, 0.05))
                .border_1()
                .border_color(tokens.border_subtle)
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.core.local_files.refresh();
                    cx.notify();
                }))
                .child(icon("refresh", 12.5, tokens.text_secondary)),
        );

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(14.0))
                .py(px(10.0))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(icon("folder-open", 14.0, tokens.accent_sage))
                        .child(section_eyebrow("LOCAL WORKSTATION", tokens)),
                )
                .child(header_actions),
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
                        .text_color(tokens.accent_sage)
                        .truncate()
                        .min_w_0()
                        .flex_1()
                        .child(cwd_display),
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
        .child(body)
        .into_any_element()
}
