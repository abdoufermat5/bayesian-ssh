//! Add / Edit SSH Connection modal with 8 fields, route mode pills, and auth toggles.

mod fields;
mod route;

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use self::fields::render_host_fields;
use self::route::{ROUTE_MODES, render_route_section, render_synced_banner};
use super::overlay_card;
use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, icon_button, key_cap, primary_cta_button};
use crate::components::motion::{ease_out_cubic, lerp};
use crate::theme_bridge::{PaletteTokens, icon};

/// Renders the Add or Edit SSH Connection modal depending on `ws.editing_host_id`.
pub fn render_add_host_modal(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let is_editing = ws.editing_host_id.is_some();
    let header_title = if is_editing {
        "Edit SSH Connection"
    } else {
        "New SSH Connection"
    };
    let header_icon = if is_editing { "edit" } else { "server" };
    let cta_label = if is_editing {
        "Update Connection"
    } else {
        "Save Connection"
    };
    let route_mode = ws.add_host_route_mode.min(ROUTE_MODES.len() - 1);

    let mut form = div()
        .id("host-modal-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .max_h(px(560.0))
        .p(px(16.0))
        .gap(px(10.0))
        .overflow_y_scroll();

    if ws.add_host_is_synced {
        form = form.child(render_synced_banner(ws, tokens, cx));
    }
    form = form.child(render_route_section(ws, route_mode, tokens, cx));
    form = form.child(render_host_fields(ws, route_mode, tokens, cx));

    let card =
        overlay_card(tokens, 500.0)
            .id("add-host-modal-card")
            .on_click(|_ev, _window, cx| {
                cx.stop_propagation();
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(16.0))
                    .py(px(12.0))
                    .border_b_1()
                    .border_color(tokens.border_subtle)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(icon(header_icon, 14.0, tokens.accent_sage))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(tokens.text_primary)
                                    .child(header_title),
                            ),
                    )
                    .child(
                        icon_button("add-host-close-btn", "x", tokens.text_secondary, tokens)
                            .on_click(cx.listener(|this, _ev, window, cx| {
                                this.close_add_host_modal();
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(form)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(16.0))
                    .py(px(12.0))
                    .border_t_1()
                    .border_color(tokens.border_subtle)
                    .bg(tokens.bg_surface)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(key_cap("Tab", tokens))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(tokens.text_muted)
                                    .child("next"),
                            )
                            .child(key_cap("Enter", tokens))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(tokens.text_muted)
                                    .child(if is_editing { "update" } else { "save" }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                ghost_button(
                                    "add-host-cancel-btn",
                                    "Cancel",
                                    tokens.text_secondary,
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    |this, _ev, window, cx| {
                                        this.close_add_host_modal();
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                primary_cta_button("add-host-save-btn", cta_label, tokens)
                                    .on_click(cx.listener(|this, _ev, window, cx| {
                                        this.submit_add_host_form();
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    })),
                            ),
                    ),
            );

    let t = ease_out_cubic(ws.motion.overlay_reveal.value);
    let slide_y = lerp(12.0, 0.0, t);

    div()
        .id("add-host-scrim")
        .occlude()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .pt(px(slide_y))
        .opacity(t)
        .bg(tokens.scrim())
        .on_click(cx.listener(|this, _ev, window, cx| {
            this.close_add_host_modal();
            window.focus(&this.focus_handle, cx);
            cx.notify();
        }))
        .child(card)
        .into_any_element()
}
