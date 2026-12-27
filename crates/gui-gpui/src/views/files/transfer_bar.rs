//! Live SFTP upload/download transfer queue bar rendered beneath the dual-pane file browser.

use bssh_gui_core::sftp::{TransferDirection, TransferJob, TransferStatus};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px, relative};

use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, pill_chip, sculpted_card, section_eyebrow};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

use super::format_bytes;

/// Renders the bottom transfer queue strip when one or more SFTP transfer jobs exist.
pub(super) fn render_transfer_bar(
    transfers: &[TransferJob],
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_count = transfers
        .iter()
        .filter(|job| {
            matches!(
                job.status,
                TransferStatus::Pending | TransferStatus::Running
            )
        })
        .count();

    let mut rows = div()
        .id("sftp-transfers-scroll")
        .flex()
        .flex_col()
        .max_h(px(136.0))
        .p(px(10.0))
        .gap(px(6.0))
        .overflow_y_scroll();

    for (idx, job) in transfers.iter().enumerate() {
        let (dir_icon, dir_color) = match job.direction {
            TransferDirection::Upload => ("upload", tokens.accent_sage),
            TransferDirection::Download => ("download", tokens.accent_steel),
        };

        let fraction = if job.bytes_total > 0 {
            (job.bytes_done as f32 / job.bytes_total as f32).clamp(0.0, 1.0)
        } else if matches!(job.status, TransferStatus::Completed) {
            1.0
        } else {
            0.0
        };

        let (status_label, status_color, err_detail) = match &job.status {
            TransferStatus::Pending => ("Pending".to_string(), tokens.text_muted, None),
            TransferStatus::Running => (format!("{:.0}%", fraction * 100.0), dir_color, None),
            TransferStatus::Completed => ("Done".to_string(), tokens.status_ok, None),
            TransferStatus::Failed(msg) => {
                ("Failed".to_string(), tokens.status_err, Some(msg.clone()))
            }
        };

        let bar_color = match &job.status {
            TransferStatus::Completed => tokens.status_ok,
            TransferStatus::Failed(_) => tokens.status_err,
            _ => dir_color,
        };

        rows = rows.child(
            div()
                .id(("sftp-transfer-row", idx))
                .flex()
                .flex_col()
                .px(px(10.0))
                .py(px(7.0))
                .gap(px(5.0))
                .rounded(px(8.0))
                .bg(tokens.tint(tokens.bg_base, 0.52))
                .border_1()
                .border_color(tokens.border_subtle)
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
                                .items_center()
                                .gap(px(7.0))
                                .min_w_0()
                                .flex_1()
                                .child(icon(dir_icon, 13.0, dir_color))
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(tokens.text_primary)
                                        .truncate()
                                        .child(job.file_name.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(10.0))
                                        .text_color(tokens.text_muted)
                                        .child(format!(
                                            "{} / {}",
                                            format_bytes(job.bytes_done),
                                            format_bytes(job.bytes_total)
                                        )),
                                )
                                .child(pill_chip(status_label, status_color, tokens)),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(4.0))
                        .rounded_full()
                        .bg(tokens.tint(tokens.text_primary, 0.08))
                        .child(
                            div()
                                .h_full()
                                .w(relative(if fraction > 0.0 {
                                    fraction.max(0.02)
                                } else {
                                    0.0
                                }))
                                .rounded_full()
                                .bg(bar_color),
                        ),
                )
                .when_some(err_detail, |el, msg| {
                    el.child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(10.0))
                            .text_color(tokens.status_err)
                            .truncate()
                            .child(msg),
                    )
                }),
        );
    }

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .w_full()
        .flex_shrink_0()
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(14.0))
                .py(px(8.0))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(icon("upload", 13.0, tokens.accent_sage))
                        .child(section_eyebrow("SFTP TRANSFERS", tokens))
                        .child(pill_chip(
                            if active_count > 0 {
                                format!("{active_count} active · {} total", transfers.len())
                            } else {
                                format!("{} completed", transfers.len())
                            },
                            if active_count > 0 {
                                tokens.accent_sage
                            } else {
                                tokens.text_secondary
                            },
                            tokens,
                        )),
                )
                .child(
                    ghost_button(
                        "sftp-clear-transfers",
                        "Clear",
                        tokens.text_secondary,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.core.remote_sftp.clear_completed_transfers();
                        cx.notify();
                    })),
                ),
        )
        .child(rows)
        .into_any_element()
}
