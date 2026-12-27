//! Breadcrumbs, editable remote path bar, filename filter, mkdir, rename, and action toolbar
//! for the remote SFTP browser pane.

use bssh_gui_core::sftp::{RemoteSftpEntry, join_remote_path, parent_remote_path};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, tinted_button};
use crate::components::overlays::PendingConfirmAction;
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

/// Renders clickable directory breadcrumbs plus an editable path input with `Go`.
pub(super) fn render_remote_path_bar(
    ws: &BsshWorkspace,
    cwd: &str,
    entry_count: usize,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let crumbs = build_breadcrumbs(cwd);
    let hover_wash = tokens.hover_wash();

    let mut crumb_row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(3.0))
        .min_w_0()
        .flex_1();

    for (idx, (label, full_path)) in crumbs.into_iter().enumerate() {
        if idx > 0 {
            crumb_row = crumb_row.child(icon("chevron-right", 10.5, tokens.text_muted));
        }
        let target = full_path.clone();
        crumb_row = crumb_row.child(
            div()
                .id(("sftp-crumb", idx))
                .px(px(5.0))
                .py(px(2.0))
                .rounded(px(4.5))
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tokens.accent_steel)
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.core.remote_sftp.navigate_to(target.clone());
                    this.sftp_path_field.set_value(target.clone());
                    this.selected_remote_file = None;
                    this.sftp_rename_target = None;
                    this.sftp_rename_focused = false;
                    cx.notify();
                }))
                .child(label),
        );
    }

    div()
        .flex()
        .flex_col()
        .px(px(14.0))
        .py(px(7.0))
        .gap(px(6.0))
        .bg(tokens.tint(tokens.bg_base, 0.56))
        .border_b_1()
        .border_color(tokens.border_subtle)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(crumb_row)
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(tokens.text_muted)
                        .whitespace_nowrap()
                        .child(format!("{entry_count} items")),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    div().flex_1().min_w(px(140.0)).child(
                        render_text_field(
                            "sftp-path-input",
                            &ws.sftp_path_field,
                            ws.sftp_path_focused,
                            Some("folder"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            focus_sftp_field(this, SftpFocus::Path);
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
                )
                .child(
                    ghost_button("sftp-path-go", "Go", tokens.accent_steel, tokens).on_click(
                        cx.listener(|this, _ev, _window, cx| {
                            let target = this.sftp_path_field.value.trim().to_string();
                            if !target.is_empty() {
                                this.core.remote_sftp.navigate_to(target);
                                this.selected_remote_file = None;
                                this.sftp_rename_target = None;
                                this.sftp_rename_focused = false;
                                this.sftp_path_focused = false;
                                cx.notify();
                            }
                        }),
                    ),
                )
                .child(
                    div().w(px(160.0)).flex_shrink_0().child(
                        render_text_field(
                            "sftp-filter-input",
                            &ws.sftp_filter_field,
                            ws.sftp_filter_focused,
                            Some("search"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            focus_sftp_field(this, SftpFocus::Filter);
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
                ),
        )
        .into_any_element()
}

/// Renders the mkdir bar, optional inline Rename row, and selected-entry actions.
pub(super) fn render_remote_action_bar(
    ws: &BsshWorkspace,
    selected_entry: Option<&RemoteSftpEntry>,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mut main_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(
            div().flex_1().min_w(px(110.0)).child(
                render_text_field(
                    "sftp-mkdir-input",
                    &ws.sftp_mkdir_field,
                    ws.sftp_mkdir_focused,
                    Some("folder"),
                    tokens,
                )
                .on_click(cx.listener(|this, _ev, window, cx| {
                    focus_sftp_field(this, SftpFocus::Mkdir);
                    window.focus(&this.focus_handle, cx);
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
        let rename_path = sel_path.clone();
        let rename_name = sel_name.clone();
        let del_path = sel_path.clone();
        let del_name = sel_name.clone();

        if !sel.is_dir {
            let dl_path = sel_path;
            let dl_name = sel_name;
            main_row = main_row.child(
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

        main_row = main_row
            .child(
                ghost_button(
                    "sftp-rename-selected",
                    "Rename",
                    tokens.text_secondary,
                    tokens,
                )
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    this.sftp_rename_target = Some(rename_path.clone());
                    this.sftp_rename_field.set_value(rename_name.clone());
                    focus_sftp_field(this, SftpFocus::Rename);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                })),
            )
            .child(
                tinted_button("sftp-delete-selected", "Delete", tokens.status_err, tokens)
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.request_confirm(PendingConfirmAction::DeleteRemotePath {
                            path: del_path.clone(),
                            name: del_name.clone(),
                        });
                        cx.notify();
                    })),
            );
    }

    let mut wrapper = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .px(px(14.0))
        .py(px(7.0))
        .border_b_1()
        .border_color(tokens.border_subtle)
        .child(main_row);

    if let Some(target_path) = ws.sftp_rename_target.clone() {
        let confirm_from = target_path.clone();
        wrapper = wrapper.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(tokens.accent_sage)
                        .whitespace_nowrap()
                        .child("RENAME TO"),
                )
                .child(
                    div().flex_1().min_w(px(120.0)).child(
                        render_text_field(
                            "sftp-rename-input",
                            &ws.sftp_rename_field,
                            ws.sftp_rename_focused,
                            Some("edit"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            focus_sftp_field(this, SftpFocus::Rename);
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
                )
                .child(
                    tinted_button("sftp-rename-confirm", "Apply", tokens.accent_sage, tokens)
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            let new_name = this.sftp_rename_field.value.trim().to_string();
                            if new_name.is_empty() {
                                this.push_toast("New filename cannot be empty");
                                cx.notify();
                                return;
                            }
                            let to_path = if new_name.starts_with('/') {
                                new_name.clone()
                            } else {
                                let parent = parent_remote_path(&confirm_from);
                                join_remote_path(&parent, &new_name)
                            };
                            this.core
                                .remote_sftp
                                .rename(confirm_from.clone(), to_path.clone());
                            this.selected_remote_file = Some(to_path);
                            this.sftp_rename_target = None;
                            this.sftp_rename_focused = false;
                            this.sftp_rename_field.clear();
                            this.push_toast(format!("Renaming remote entry to {new_name}"));
                            cx.notify();
                        })),
                )
                .child(
                    ghost_button("sftp-rename-cancel", "Cancel", tokens.text_muted, tokens)
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.sftp_rename_target = None;
                            this.sftp_rename_focused = false;
                            this.sftp_rename_field.clear();
                            cx.notify();
                        })),
                ),
        );
    }

    wrapper.into_any_element()
}

pub(super) enum SftpFocus {
    Path,
    Filter,
    Mkdir,
    Rename,
}

pub(super) fn focus_sftp_field(ws: &mut BsshWorkspace, target: SftpFocus) {
    ws.sftp_path_focused = matches!(target, SftpFocus::Path);
    ws.sftp_filter_focused = matches!(target, SftpFocus::Filter);
    ws.sftp_mkdir_focused = matches!(target, SftpFocus::Mkdir);
    ws.sftp_rename_focused = matches!(target, SftpFocus::Rename);
}

pub(super) fn clear_sftp_focus(ws: &mut BsshWorkspace) {
    ws.sftp_path_focused = false;
    ws.sftp_filter_focused = false;
    ws.sftp_mkdir_focused = false;
    ws.sftp_rename_focused = false;
}

fn build_breadcrumbs(cwd: &str) -> Vec<(String, String)> {
    let trimmed = cwd.trim();
    if trimmed.is_empty() || trimmed == "/" {
        return vec![("/".to_string(), "/".to_string())];
    }
    let mut crumbs = vec![("/".to_string(), "/".to_string())];
    let mut acc = String::new();
    for segment in trimmed.split('/').filter(|s| !s.is_empty()) {
        acc.push('/');
        acc.push_str(segment);
        crumbs.push((segment.to_string(), acc.clone()));
    }
    crumbs
}
