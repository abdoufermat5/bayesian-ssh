//! Left-bottom `Card-BayesianRadar` card showing top Bayesian target predictions.

use bssh_gui_core::events::{PqcBadge, WorkspaceMode};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};
use uuid::Uuid;

use super::helpers::strip_uri_scheme;
use crate::app::BsshWorkspace;
use crate::components::badges::{pqc_badge, primary_cta_button, section_eyebrow, status_dot};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, shadow_card};

struct RadarRowData {
    host_name: String,
    subtitle: String,
    pqc: PqcBadge,
    confidence_label: String,
    online: bool,
    fleet_id: Option<Uuid>,
}

pub(super) fn render_bayesian_radar_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let predictions = ws.core.bayesian.top_predictions(5);
    let utc_clock = ws.core.format_clock_hm(chrono::Utc::now());

    let rows: Vec<RadarRowData> = if !predictions.is_empty() {
        predictions
            .into_iter()
            .map(|pred| {
                let matched = ws.core.fleet.iter().find(|f| {
                    f.name == pred.host_name
                        || (!pred.host_uri.is_empty() && f.host_uri == pred.host_uri)
                });
                let subtitle = matched
                    .map(|f| strip_uri_scheme(&f.host_uri))
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        let cleaned = strip_uri_scheme(&pred.host_uri);
                        (!cleaned.is_empty()).then_some(cleaned)
                    })
                    .unwrap_or(pred.reason);
                let pct = (pred.confidence * 100.0).clamp(0.0, 100.0).round() as u32;

                RadarRowData {
                    host_name: pred.host_name,
                    subtitle,
                    pqc: matched.map(|f| f.pqc.clone()).unwrap_or_default(),
                    confidence_label: format!("{pct}%"),
                    online: matched.is_none_or(|f| f.online),
                    fleet_id: matched.map(|f| f.id),
                }
            })
            .collect()
    } else {
        ws.core
            .fleet
            .iter()
            .take(5)
            .map(|item| RadarRowData {
                host_name: item.name.clone(),
                subtitle: strip_uri_scheme(&item.host_uri),
                pqc: item.pqc.clone(),
                confidence_label: "--".to_string(),
                online: item.online,
                fleet_id: Some(item.id),
            })
            .collect()
    };

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(16.0))
        .pt(px(14.0))
        .pb(px(6.0))
        .flex_shrink_0()
        .child(section_eyebrow("BAYESIAN POSTERIOR RADAR", tokens))
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .text_color(tokens.text_muted)
                .whitespace_nowrap()
                .child(utc_clock),
        );

    let wave_graphic = gpui::img("bg/bayesian-curve.svg")
        .w_full()
        .h(px(52.0))
        .object_fit(gpui::ObjectFit::Fill)
        .flex_shrink_0();

    let list_body = if rows.is_empty() {
        div()
            .id("mc-radar-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .px(px(18.0))
            .pb(px(14.0))
            .gap(px(10.0))
            .overflow_y_scroll()
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens.text_primary)
                    .child("No saved hosts yet"),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(tokens.text_secondary)
                    .text_center()
                    .child(
                        "Add your first SSH host to enable 1-click Bayesian launch predictions.",
                    ),
            )
            .child(
                primary_cta_button("mc-radar-add-conn", "+ Add Connection", tokens).on_click(
                    cx.listener(|this, _ev, _window, cx| {
                        this.open_add_host_modal();
                        cx.notify();
                    }),
                ),
            )
    } else {
        let hover_wash = tokens.hover_wash();
        let border_strong = tokens.border_strong;
        let mut scroll = div()
            .id("mc-radar-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .px(px(12.0))
            .pb(px(10.0))
            .gap(px(6.0))
            .overflow_y_scroll();

        for (idx, row) in rows.into_iter().enumerate() {
            let host_label = row.host_name.clone();
            let fleet_id = row.fleet_id;
            let dot_col = if row.online {
                tokens.accent_sage
            } else {
                tokens.text_muted
            };

            scroll = scroll.child(
                div()
                    .id(("mc-radar-row", idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .rounded(px(12.0))
                    .px(px(12.0))
                    .py(px(9.0))
                    .bg(tokens.tint(tokens.bg_base, 0.55))
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_wash).border_color(border_strong))
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        if let Some(fid) = fleet_id {
                            match this.core.connect_fleet_item(fid) {
                                Ok(_) => {
                                    window.focus(&this.focus_handle, cx);
                                    this.push_toast(format!("Connected to {host_label}"));
                                }
                                Err(err) => {
                                    this.push_toast(format!(
                                        "Connect failed ({host_label}): {err}"
                                    ));
                                }
                            }
                        } else {
                            this.core.set_mode(WorkspaceMode::Fleet);
                            this.push_toast(format!(
                                "Host '{host_label}' is not currently in saved Fleet"
                            ));
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(9.0))
                            .min_w_0()
                            .flex_1()
                            .child(status_dot(dot_col, 6.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.5))
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(tokens.text_primary)
                                            .truncate()
                                            .child(row.host_name),
                                    )
                                    .child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_size(px(10.0))
                                            .text_color(tokens.text_muted)
                                            .truncate()
                                            .child(row.subtitle),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .flex_shrink_0()
                            .child(pqc_badge(&row.pqc, tokens))
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(tokens.accent_sage)
                                    .whitespace_nowrap()
                                    .child(row.confidence_label),
                            ),
                    ),
            );
        }

        scroll
    };

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .rounded(px(20.0))
        .bg(tokens.card_bg())
        .border_1()
        .border_color(tokens.card_border())
        .shadow(shadow_card())
        .overflow_hidden()
        .child(header)
        .child(wave_graphic)
        .child(list_body)
        .into_any_element()
}
