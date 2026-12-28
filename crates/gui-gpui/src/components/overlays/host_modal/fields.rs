//! Connection form fields (name, host, user/port, identity key, bastion, tags) and auth toggles.

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::route::ROUTE_MODES;
use crate::app::BsshWorkspace;
use crate::components::badges::section_eyebrow;
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{PaletteTokens, icon};

pub(super) fn render_host_fields(
    ws: &BsshWorkspace,
    route_mode: usize,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_field = ws.add_host_active_field.min(7);
    let (_route_label, _route_placeholder, host_hint) = ROUTE_MODES[route_mode];
    let show_bastion_row = route_mode == 0
        || route_mode == 1
        || ws.add_host_is_synced
        || !ws.add_host_fields[5].value.trim().is_empty();
    let show_kerberos = ws.core.settings.modules.kerberos;

    let mut fields = div().flex().flex_col().gap(px(10.0));

    fields = fields.child(render_form_field_block(
        0,
        "NAME",
        Some("server"),
        "Display alias",
        active_field == 0,
        ws,
        tokens,
        cx,
    ));
    fields = fields.child(render_form_field_block(
        1,
        "HOST / INSTANCE / URI",
        Some("globe"),
        host_hint,
        active_field == 1,
        ws,
        tokens,
        cx,
    ));
    fields = fields.child(
        div()
            .flex()
            .flex_row()
            .w_full()
            .gap(px(10.0))
            .child(div().flex_1().min_w_0().child(render_form_field_block(
                2,
                "USER",
                Some("users"),
                "SSH username",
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
                        "PORT",
                        None,
                        "Default 22",
                        active_field == 3,
                        ws,
                        tokens,
                        cx,
                    )),
            ),
    );
    fields = fields.child(render_form_field_block(
        4,
        "IDENTITY KEY",
        Some("key"),
        "e.g. ~/.ssh/id_ed25519",
        active_field == 4,
        ws,
        tokens,
        cx,
    ));

    if show_bastion_row {
        let bastion_hint = if ws.add_host_jump_via_hypervisor {
            "Uses hypervisor node unless overridden"
        } else if route_mode == 1 {
            "Required for Bastion"
        } else {
            "Optional"
        };
        fields = fields.child(
            div()
                .flex()
                .flex_row()
                .w_full()
                .gap(px(10.0))
                .child(div().flex_1().min_w_0().child(render_form_field_block(
                    5,
                    "BASTION / JUMP HOST",
                    Some("network"),
                    bastion_hint,
                    active_field == 5,
                    ws,
                    tokens,
                    cx,
                )))
                .child(
                    div()
                        .w(px(148.0))
                        .flex_shrink_0()
                        .child(render_form_field_block(
                            6,
                            "BASTION USER",
                            Some("users"),
                            "Optional",
                            active_field == 6,
                            ws,
                            tokens,
                            cx,
                        )),
                ),
        );
    }

    fields = fields.child(render_form_field_block(
        7,
        "TAGS",
        Some("sliders"),
        "Comma-separated",
        active_field == 7,
        ws,
        tokens,
        cx,
    ));

    let mut toggles = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .pt(px(2.0))
        .child(
            render_auth_toggle(
                "add-host-toggle-agent",
                "Forward Agent (-A)",
                ws.add_host_forward_agent,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.add_host_forward_agent = !this.add_host_forward_agent;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        );

    if show_kerberos {
        toggles = toggles.child(
            render_auth_toggle(
                "add-host-toggle-krb",
                "Use Kerberos (-K)",
                ws.add_host_use_kerberos,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.add_host_use_kerberos = !this.add_host_use_kerberos;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        );
    }

    fields
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(section_eyebrow("SECURITY & AUTH", tokens))
                .child(toggles),
        )
        .into_any_element()
}

fn render_auth_toggle(
    id: &'static str,
    label: &'static str,
    enabled: bool,
    tokens: &PaletteTokens,
) -> gpui::Stateful<gpui::Div> {
    let hover_wash = tokens.hover_wash();
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(9.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .bg(if enabled {
            tokens.tint(tokens.status_ok, 0.14)
        } else {
            tokens.tint(tokens.text_primary, 0.04)
        })
        .border_1()
        .border_color(if enabled {
            tokens.tint(tokens.status_ok, 0.42)
        } else {
            tokens.border_subtle
        })
        .text_size(px(11.0))
        .font_weight(if enabled {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(if enabled {
            tokens.status_ok
        } else {
            tokens.text_secondary
        })
        .cursor_pointer()
        .when(!enabled, |el| el.hover(move |s| s.bg(hover_wash)))
        .child(icon(
            if enabled { "check" } else { "lock" },
            11.5,
            if enabled {
                tokens.status_ok
            } else {
                tokens.text_muted
            },
        ))
        .child(label)
}

#[expect(
    clippy::too_many_arguments,
    reason = "form field descriptor parameters keep the 8-field modal DRY"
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
