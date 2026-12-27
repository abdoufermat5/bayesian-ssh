//! Dual-pane Files & SFTP Browser view (`WorkspaceMode::Files`).
//!
//! - Left pane: 100% real local filesystem browser backed by `ws.core.local_files`
//!   (`LocalFileBrowser`) with directory navigation, up/hidden/refresh controls,
//!   human-readable sizes, Unix modes, modified timestamps, and error reporting.
//! - Right pane: Remote SFTP session panel reflecting the active remote SSH session
//!   (or an honest empty state prompting the user to connect to an SSH host).

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use bssh_gui_core::terminal::TerminalSessionSummary;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px, relative};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, pqc_badge, primary_cta_button, sculpted_card, section_eyebrow,
};
use crate::components::resize_handle::{ResizeTarget, col_resize_handle};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

/// Renders the Dual-Pane Local Files & Remote SFTP view with a resizable center divider.
pub fn render_files(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let remote_session = ws
        .active_session()
        .filter(|s| !s.host_uri.starts_with("local://"));

    div()
        .flex()
        .flex_row()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(16.0))
        .py(px(8.0))
        .child(
            div()
                .flex()
                .flex_col()
                .w(relative(ws.splits.files_split_ratio))
                .min_w(px(240.0))
                .h_full()
                .min_h_0()
                .flex_shrink_0()
                .child(render_local_browser_pane(ws, tokens, cx)),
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
                .child(render_remote_sftp_pane(remote_session.as_ref(), tokens, cx)),
        )
        .into_any_element()
}

fn render_local_browser_pane(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let browser = &ws.core.local_files;
    let cwd_display = browser.cwd.display().to_string();
    let show_hidden = browser.show_hidden;
    let entry_count = browser.entries.len();
    let hover_wash = tokens.hover_wash();

    let mut body = div()
        .id("local-files-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(10.0))
        .gap(px(2.0))
        .overflow_y_scroll();

    // Column header
    body = body.child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .px(px(8.0))
            .py(px(5.0))
            .text_size(px(10.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tokens.text_muted)
            .child(div().flex_1().min_w_0().child("NAME"))
            .child(div().w(px(86.0)).flex_shrink_0().child("MODE"))
            .child(div().w(px(72.0)).flex_shrink_0().child("SIZE"))
            .child(div().w(px(116.0)).flex_shrink_0().child("MODIFIED")),
    );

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
                        .child(if show_hidden {
                            "This directory is empty."
                        } else {
                            "No visible files in this directory."
                        }),
                ),
        );
    } else {
        for (idx, entry) in browser.entries.iter().enumerate() {
            let is_dir = entry.is_dir;
            let entry_path = entry.path.clone();
            let size_label = if is_dir {
                "—".to_string()
            } else {
                format_bytes(entry.size_bytes)
            };

            body = body.child(
                div()
                    .id(("local-file-row", idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .px(px(8.0))
                    .py(px(6.5))
                    .rounded(px(7.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_wash))
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        if is_dir {
                            this.core.local_files.navigate_to(entry_path.clone());
                            cx.notify();
                        }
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
                                } else {
                                    tokens.text_muted
                                },
                            ))
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(11.5))
                                    .font_weight(if is_dir {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if is_dir {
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
                            .child(entry.mode_str.clone()),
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
                    ),
            );
        }
    }

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .child(
            // Pane header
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
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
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
                        ),
                ),
        )
        .child(
            // Real cwd path bar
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

fn render_remote_sftp_pane(
    remote_session: Option<&TerminalSessionSummary>,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    if let Some(session) = remote_session {
        let remote_cwd = session
            .cwd
            .clone()
            .unwrap_or_else(|| "~ (remote home)".to_string());
        let host_uri = session.host_uri.clone();
        let host_title = session.title.clone();

        return sculpted_card(tokens)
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
                                    .child(host_title.clone()),
                            ),
                    )
                    .child(pqc_badge(&session.pqc, tokens)),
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
                            .child(remote_cwd),
                    )
                    .child(pill_chip("Connected", tokens.status_ok, tokens)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .p(px(28.0))
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(44.0))
                            .h(px(44.0))
                            .rounded(px(12.0))
                            .bg(tokens.tint(tokens.accent_steel, 0.12))
                            .border_1()
                            .border_color(tokens.tint(tokens.accent_steel, 0.28))
                            .child(icon("server", 20.0, tokens.accent_steel)),
                    )
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tokens.text_primary)
                            .child(format!("Active SSH session: {host_title}")),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(11.0))
                            .text_color(tokens.text_muted)
                            .child(host_uri),
                    )
                    .child(
                        div()
                            .max_w(px(380.0))
                            .text_size(px(11.5))
                            .text_color(tokens.text_secondary)
                            .child(
                                "Use `bssh sftp` or `scp` over this session to transfer files between your local directory and the remote host.",
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                primary_cta_button(
                                    "sftp-return-terminal",
                                    "Open Terminal",
                                    tokens,
                                )
                                .on_click(cx.listener(|this, _ev, _window, cx| {
                                    this.core.set_mode(WorkspaceMode::Focus);
                                    cx.notify();
                                })),
                            )
                            .child(
                                ghost_button(
                                    "sftp-switch-host",
                                    "Switch Host",
                                    tokens.text_secondary,
                                    tokens,
                                )
                                .on_click(cx.listener(|this, _ev, _window, cx| {
                                    this.core.set_mode(WorkspaceMode::Fleet);
                                    cx.notify();
                                })),
                            ),
                    ),
            )
            .into_any_element();
    }

    // Honest empty state when no remote SSH session is connected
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
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(icon("globe", 14.0, tokens.text_muted))
                        .child(section_eyebrow("REMOTE SFTP", tokens)),
                )
                .child(pill_chip("Disconnected", tokens.text_muted, tokens)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .items_center()
                .justify_center()
                .p(px(28.0))
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(44.0))
                        .h(px(44.0))
                        .rounded(px(12.0))
                        .bg(tokens.tint(tokens.text_primary, 0.05))
                        .border_1()
                        .border_color(tokens.border_subtle)
                        .child(icon("globe", 20.0, tokens.text_muted)),
                )
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child("No remote SSH session connected"),
                )
                .child(
                    div()
                        .max_w(px(360.0))
                        .text_size(px(11.5))
                        .text_color(tokens.text_secondary)
                        .child(
                            "Connect to a saved SSH host from Fleet or press ^K Spotlight to inspect and transfer remote SFTP files.",
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            primary_cta_button("sftp-open-fleet", "Browse Fleet", tokens).on_click(
                                cx.listener(|this, _ev, _window, cx| {
                                    this.core.set_mode(WorkspaceMode::Fleet);
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            ghost_button(
                                "sftp-open-spotlight",
                                "Quick Connect (^K)",
                                tokens.text_secondary,
                                tokens,
                            )
                            .on_click(cx.listener(|this, _ev, _window, cx| {
                                this.core.set_overlay(OverlayKind::Spotlight);
                                cx.notify();
                            })),
                        ),
                ),
        )
        .into_any_element()
}

fn format_bytes(bytes: u64) -> String {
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
