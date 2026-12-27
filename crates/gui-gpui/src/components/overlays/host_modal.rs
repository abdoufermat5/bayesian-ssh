//! Add / Edit SSH Connection modal with 6 interactive fields persisted to SQLite.

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::overlay_card;
use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, icon_button, key_cap, primary_cta_button, section_eyebrow,
};
use crate::components::motion::{ease_out_cubic, lerp};
use crate::components::text_input::render_text_field;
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
    let active_field = ws.add_host_active_field.min(5);

    let field_defs: [(&'static str, Option<&'static str>, &'static str); 6] = [
        ("NAME", Some("server"), "Display alias"),
        ("HOST / IP", Some("globe"), "Required"),
        ("USER", Some("users"), "SSH username"),
        ("PORT", None, "Default 22"),
        ("BASTION / JUMP HOST", Some("network"), "Optional"),
        ("TAGS", Some("sliders"), "Comma-separated"),
    ];

    let mut form = div().flex().flex_col().p(px(16.0)).gap(px(10.0));

    form = form.child(render_form_field_block(
        0,
        field_defs[0].0,
        field_defs[0].1,
        field_defs[0].2,
        active_field == 0,
        ws,
        tokens,
        cx,
    ));

    form = form.child(render_form_field_block(
        1,
        field_defs[1].0,
        field_defs[1].1,
        field_defs[1].2,
        active_field == 1,
        ws,
        tokens,
        cx,
    ));

    form = form.child(
        div()
            .flex()
            .flex_row()
            .w_full()
            .gap(px(10.0))
            .child(div().flex_1().min_w_0().child(render_form_field_block(
                2,
                field_defs[2].0,
                field_defs[2].1,
                field_defs[2].2,
                active_field == 2,
                ws,
                tokens,
                cx,
            )))
            .child(
                div()
                    .w(px(116.0))
                    .flex_shrink_0()
                    .child(render_form_field_block(
                        3,
                        field_defs[3].0,
                        field_defs[3].1,
                        field_defs[3].2,
                        active_field == 3,
                        ws,
                        tokens,
                        cx,
                    )),
            ),
    );

    form = form.child(render_form_field_block(
        4,
        field_defs[4].0,
        field_defs[4].1,
        field_defs[4].2,
        active_field == 4,
        ws,
        tokens,
        cx,
    ));

    form = form.child(render_form_field_block(
        5,
        field_defs[5].0,
        field_defs[5].1,
        field_defs[5].2,
        active_field == 5,
        ws,
        tokens,
        cx,
    ));

    let card =
        overlay_card(tokens, 460.0)
            .id("add-host-modal-card")
            .on_click(|_ev, _window, _cx| {
                // Swallow click so backdrop scrim does not close the dialog.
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
                                this.add_host_open = false;
                                this.editing_host_id = None;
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
                                        this.add_host_open = false;
                                        this.editing_host_id = None;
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
            this.add_host_open = false;
            this.editing_host_id = None;
            window.focus(&this.focus_handle, cx);
            cx.notify();
        }))
        .child(card)
        .into_any_element()
}

#[expect(
    clippy::too_many_arguments,
    reason = "form field descriptor parameters keep the 6-field modal DRY"
)]
fn render_form_field_block(
    idx: usize,
    label: &'static str,
    icon_name: Option<&'static str>,
    hint: &'static str,
    focused: bool,
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(section_eyebrow(label, tokens))
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(tokens.text_muted)
                        .child(hint),
                ),
        )
        .child(
            render_text_field(
                ("add-host-field", idx),
                &ws.add_host_fields[idx],
                focused,
                icon_name,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, window, cx| {
                this.add_host_active_field = idx;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        )
        .into_any_element()
}
