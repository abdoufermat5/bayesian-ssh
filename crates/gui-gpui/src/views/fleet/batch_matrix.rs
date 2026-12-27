//! Contextual Parallel Batch Exec side panel with scrollable per-host output results.

use bssh_gui_core::app_core::BatchHostOutput;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, icon_button, pill_chip, primary_cta_button, sculpted_card, section_eyebrow,
    status_dot,
};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_batch_panel(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let selected_items: Vec<_> = ws
        .batch_selected_hosts
        .iter()
        .filter_map(|id| ws.core.fleet.iter().find(|item| item.id == *id))
        .collect();
    let batch_count = selected_items.len();
    let selected_ids: Vec<_> = selected_items.iter().map(|i| i.id).collect();
    let run_ids = selected_ids.clone();
    let open_ids = selected_ids;

    let mut rows = div()
        .id("fleet-batch-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(12.0))
        .gap(px(6.0))
        .overflow_y_scroll();

    for item in &selected_items {
        let item_id = item.id;
        rows = rows.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(10.0))
                .py(px(7.0))
                .gap(px(8.0))
                .rounded(px(8.0))
                .bg(tokens.tint(tokens.bg_base, 0.50))
                .border_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(1.5))
                        .min_w_0()
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tokens.text_primary)
                                .truncate()
                                .child(item.name.clone()),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(9.5))
                                .text_color(tokens.text_muted)
                                .truncate()
                                .child(item.host_uri.clone()),
                        ),
                )
                .child(
                    icon_button(
                        ("batch-remove", item_id.as_u128() as usize),
                        "x",
                        tokens.text_muted,
                        tokens,
                    )
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.batch_selected_hosts.retain(|id| *id != item_id);
                        cx.notify();
                    })),
                ),
        );
    }

    let results_section = render_batch_outputs(&ws.core.last_batch_results, tokens);

    let footer = div()
        .flex()
        .flex_col()
        .p(px(12.0))
        .gap(px(8.0))
        .border_t_1()
        .border_color(tokens.border_subtle)
        .bg(tokens.tint(tokens.bg_base, 0.35))
        .child(section_eyebrow("BATCH COMMAND", tokens))
        .child(
            render_text_field(
                "fleet-batch-cmd-input",
                &ws.batch_cmd_field,
                ws.batch_cmd_focused,
                Some("terminal"),
                tokens,
            )
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.batch_cmd_focused = true;
                this.fleet_search_focused = false;
                this.source_active_key = None;
                this.bulk_bastion_active = None;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        )
        .child(
            primary_cta_button("batch-run-btn", "Run Batch", tokens)
                .w_full()
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    let cmd = this.batch_cmd_field.value.trim().to_string();
                    if cmd.is_empty() {
                        this.push_toast("Enter a command to execute across selected hosts");
                        cx.notify();
                        return;
                    }
                    match this.core.run_batch_command(&run_ids, &cmd) {
                        Ok(summary) => {
                            this.push_toast(format!("Batch complete: {summary}"));
                        }
                        Err(err) => {
                            this.push_toast(format!("Batch failed: {err}"));
                        }
                    }
                    cx.notify();
                })),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    ghost_button(
                        "batch-open-all-btn",
                        "Open Selected",
                        tokens.text_primary,
                        tokens,
                    )
                    .flex_1()
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        let mut opened = 0usize;
                        for id in &open_ids {
                            if this.core.connect_fleet_item(*id).is_ok() {
                                opened += 1;
                            }
                        }
                        window.focus(&this.focus_handle, cx);
                        this.push_toast(format!("Opened {opened} batch session(s)"));
                        cx.notify();
                    })),
                )
                .child(
                    ghost_button("batch-clear-btn", "Clear", tokens.text_secondary, tokens)
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.batch_selected_hosts.clear();
                            this.batch_cmd_focused = false;
                            cx.notify();
                        })),
                ),
        );

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .w(px(ws.clamp_panel_width(
            ws.splits.fleet_batch_width,
            260.0,
            440.0,
        )))
        .flex_shrink_0()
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
                        .gap(px(7.0))
                        .child(icon("radio", 13.5, tokens.accent_sage))
                        .child(section_eyebrow("PARALLEL BATCH", tokens)),
                )
                .child(pill_chip(
                    format!("{batch_count} selected"),
                    tokens.accent_sage,
                    tokens,
                )),
        )
        .child(rows)
        .when_some(results_section, |el, sec| el.child(sec))
        .child(footer)
        .into_any_element()
}

fn render_batch_outputs(results: &[BatchHostOutput], tokens: &PaletteTokens) -> Option<AnyElement> {
    if results.is_empty() {
        return None;
    }

    let ok_count = results.iter().filter(|r| r.success).count();
    let mut output_list = div()
        .id("fleet-batch-output-scroll")
        .flex()
        .flex_col()
        .max_h(px(180.0))
        .gap(px(6.0))
        .overflow_y_scroll();

    for res in results {
        let dot_color = if res.success {
            tokens.status_ok
        } else {
            tokens.status_err
        };
        let border_color = if res.success {
            tokens.tint(tokens.status_ok, 0.28)
        } else {
            tokens.tint(tokens.status_err, 0.32)
        };
        output_list = output_list.child(
            div()
                .flex()
                .flex_col()
                .p(px(8.0))
                .gap(px(4.0))
                .rounded(px(7.0))
                .bg(tokens.bg_base)
                .border_1()
                .border_color(border_color)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(status_dot(dot_color, 5.5))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_primary)
                                .truncate()
                                .child(res.host_name.clone()),
                        ),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(if res.success {
                            tokens.text_secondary
                        } else {
                            tokens.status_err
                        })
                        .child(if res.output.trim().is_empty() {
                            "(no output)".to_string()
                        } else {
                            res.output.clone()
                        }),
                ),
        );
    }

    Some(
        div()
            .flex()
            .flex_col()
            .px(px(12.0))
            .py(px(10.0))
            .gap(px(6.0))
            .border_t_1()
            .border_color(tokens.border_subtle)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(section_eyebrow("LAST RESULTS", tokens))
                    .child(pill_chip(
                        format!("{ok_count}/{} ok", results.len()),
                        if ok_count == results.len() {
                            tokens.status_ok
                        } else {
                            tokens.ai_amber
                        },
                        tokens,
                    )),
            )
            .child(output_list)
            .into_any_element(),
    )
}
