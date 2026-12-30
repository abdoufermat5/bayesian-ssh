//! Dual-pane Files & SFTP Browser view (`WorkspaceMode::Files`).
//!
//! - Left pane (`local_pane`): real local filesystem browser (`ws.core.local_files`) with row
//!   selection, double-click directory entry, and quick Upload action when SFTP is connected.
//! - Right pane (`remote_pane`): live SFTP session browser (`ws.core.remote_sftp`) with host
//!   picker, directory listing, inline New Folder, Download/Delete, and OS drag-and-drop upload.
//! - Bottom bar (`transfer_bar`): live upload/download transfer queue with progress & clear.

mod local_pane;
mod remote_connect;
mod remote_pane;
mod remote_toolbar;
mod transfer_bar;

use gpui::{
    AnyElement, Context, Div, ElementId, FontWeight, Stateful, div, prelude::*, px, relative,
};

use crate::app::BsshWorkspace;
use crate::components::resize_handle::{ResizeTarget, col_resize_handle};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

/// Renders the Dual-Pane Local Files & Remote SFTP view with a resizable divider and transfer bar.
pub fn render_files(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let sftp_snap = ws.core.remote_sftp.snapshot();
    let has_transfers = !sftp_snap.transfers.is_empty();

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(16.0))
        .py(px(8.0))
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .w(relative(ws.splits.files_split_ratio))
                        .min_w(px(240.0))
                        .h_full()
                        .min_h_0()
                        .flex_shrink_0()
                        .child(local_pane::render_local_browser_pane(
                            ws, &sftp_snap, tokens, cx,
                        )),
                )
                .child(col_resize_handle(
                    "files-col-resize",
                    ResizeTarget::FilesCol,
                    ws,
                    tokens,
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(240.0))
                        .h_full()
                        .min_h_0()
                        .child(remote_pane::render_remote_sftp_pane(
                            ws, &sftp_snap, tokens, cx,
                        )),
                ),
        )
        .when(has_transfers, |el| {
            el.child(transfer_bar::render_transfer_bar(
                &sftp_snap.transfers,
                tokens,
                cx,
            ))
        })
        .into_any_element()
}

pub(super) fn file_table_header(tokens: &PaletteTokens) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .px(px(8.0))
        .py(px(5.0))
        .gap(px(6.0))
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(tokens.text_muted)
        .flex_shrink_0()
        .child(div().flex_1().min_w(px(110.0)).child("NAME"))
        .child(div().w(px(74.0)).flex_shrink_0().child("MODE"))
        .child(div().w(px(66.0)).flex_shrink_0().text_right().child("SIZE"))
        .child(
            div()
                .w(px(108.0))
                .flex_shrink_0()
                .text_right()
                .child("MODIFIED"),
        )
}

pub(super) fn error_banner(err_msg: &str, tokens: &PaletteTokens) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(tokens.tint(tokens.status_err, 0.10))
        .border_1()
        .border_color(tokens.tint(tokens.status_err, 0.32))
        .child(icon("alert", 14.0, tokens.status_err))
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .text_color(tokens.status_err)
                .min_w_0()
                .flex_1()
                .child(err_msg.to_string()),
        )
}

pub(super) fn nav_chip(
    id: impl Into<ElementId>,
    icon_name: &'static str,
    label: Option<&'static str>,
    tokens: &PaletteTokens,
) -> Stateful<Div> {
    let hover_wash = tokens.hover_wash();
    let base = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.0))
        .h(px(26.0))
        .rounded(px(7.0))
        .bg(tokens.tint(tokens.text_primary, 0.05))
        .border_1()
        .border_color(tokens.border_subtle)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_wash));
    match label {
        Some(text) => base
            .px(px(8.0))
            .child(icon(icon_name, 12.0, tokens.text_secondary))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(tokens.text_secondary)
                    .child(text),
            ),
        None => base
            .w(px(28.0))
            .child(icon(icon_name, 12.5, tokens.text_secondary)),
    }
}

pub(super) fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}
