//! Display timezone picker card rendered inside `Settings -> Appearance`.

use bayesian_ssh::config::{COMMON_TIMEZONES, DisplayTimezone};
use bssh_gui_core::events::ToastLevel;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{pill_chip, primary_cta_button, sculpted_card, section_eyebrow};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_timezone_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_tz = ws.core.display_timezone().clone();
    let active_id = active_tz.canonical_id();
    let preview = active_tz.preview_now();
    let hover_wash = tokens.hover_wash();

    let mut chips = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(7.0));

    for (idx, &(zone_id, display_label)) in COMMON_TIMEZONES.iter().enumerate() {
        let selected = active_id.eq_ignore_ascii_case(zone_id);
        chips = chips.child(
            div()
                .id(("settings-tz-chip", idx))
                .flex()
                .items_center()
                .h(px(27.0))
                .px(px(10.0))
                .rounded(px(7.0))
                .bg(if selected {
                    tokens.tint(tokens.accent_sage, 0.16)
                } else {
                    tokens.tint(tokens.bg_base, 0.52)
                })
                .border_1()
                .border_color(if selected {
                    tokens.tint(tokens.accent_sage, 0.45)
                } else {
                    tokens.border_subtle
                })
                .text_size(px(11.5))
                .font_weight(if selected {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if selected {
                    tokens.accent_sage
                } else {
                    tokens.text_secondary
                })
                .cursor_pointer()
                .hover(move |s| if selected { s } else { s.bg(hover_wash) })
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    apply_timezone(this, zone_id);
                    cx.notify();
                }))
                .child(display_label),
        );
    }

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .p(px(18.0))
        .gap(px(12.0))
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
                        .gap(px(8.0))
                        .child(icon("clock", 14.0, tokens.accent_sage))
                        .child(section_eyebrow("TIMEZONE & CLOCK", tokens)),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .child(pill_chip(preview, tokens.accent_sage, tokens)),
                ),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(tokens.text_secondary)
                .child(
                    "Controls how timestamps render across Mission Control, Scheduler history, Updates, and Inventory sync logs. All database storage stays UTC.",
                ),
        )
        .child(chips)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .pt(px(4.0))
                .border_t_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(220.0))
                        .child(
                            render_text_field(
                                "settings-tz-custom-input",
                                &ws.timezone_custom_field,
                                ws.timezone_custom_focused,
                                Some("globe"),
                                tokens,
                            )
                            .on_click(cx.listener(|this, _ev, window, cx| {
                                this.timezone_custom_focused = true;
                                this.llm_active_field = None;
                                this.terminal_font_focused = false;
                                this.vault_passphrase_focused = false;
                                this.vault_secret_focused = false;
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            })),
                        ),
                )
                .child(
                    primary_cta_button("settings-tz-apply-btn", "Apply Zone", tokens).on_click(
                        cx.listener(|this, _ev, _window, cx| {
                            let raw = this.timezone_custom_field.value.clone();
                            apply_timezone(this, &raw);
                            this.timezone_custom_focused = false;
                            cx.notify();
                        }),
                    ),
                ),
        )
        .into_any_element()
}

pub(crate) fn apply_timezone(ws: &mut BsshWorkspace, raw: &str) {
    match DisplayTimezone::parse(raw) {
        Ok(tz) => {
            let label = tz.label();
            let canonical = tz.canonical_id();
            ws.core.set_display_timezone(tz);
            ws.timezone_custom_field.set_value(canonical);
            ws.persist_settings();
            ws.push_toast_with_level(
                ToastLevel::Success,
                format!("Display timezone set to {label}"),
            );
        }
        Err(err) => {
            ws.push_toast_with_level(ToastLevel::Warning, format!("Invalid timezone: {err}"));
        }
    }
}
