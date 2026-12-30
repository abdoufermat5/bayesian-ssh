//! Inline SSH keypair generation strip.

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, primary_cta_button, section_eyebrow};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens};

pub(super) fn render_keygen_strip(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let hover_wash = tokens.hover_wash();
    let mut type_pills = div().flex().flex_row().items_center().gap(px(4.0));
    for (idx, label) in [(0usize, "ed25519"), (1usize, "rsa")] {
        let active = ws.keygen_type_index == idx;
        type_pills = type_pills.child(
            div()
                .id(("trust-keygen-type", idx))
                .px(px(9.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .font_family(FONT_MONO)
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .bg(if active {
                    tokens.tint(tokens.accent_sage, 0.16)
                } else {
                    tokens.tint(tokens.text_primary, 0.04)
                })
                .border_1()
                .border_color(if active {
                    tokens.accent_sage
                } else {
                    tokens.border_subtle
                })
                .text_color(if active {
                    tokens.accent_sage
                } else {
                    tokens.text_secondary
                })
                .cursor_pointer()
                .when(!active, |el| el.hover(move |s| s.bg(hover_wash)))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.keygen_type_index = idx;
                    cx.notify();
                }))
                .child(label),
        );
    }

    div()
        .flex()
        .flex_col()
        .p(px(12.0))
        .gap(px(9.0))
        .rounded(px(9.0))
        .bg(tokens.bg_base)
        .border_1()
        .border_color(tokens.tint(tokens.accent_sage, 0.32))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(section_eyebrow("GENERATE SSH KEYPAIR", tokens))
                .child(type_pills),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div().flex_1().min_w_0().child(
                        render_text_field(
                            "trust-keygen-name",
                            &ws.keygen_name_field,
                            ws.keygen_focused,
                            Some("key"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.keygen_focused = true;
                            this.krb_active_field = None;
                            this.teams_passphrase_focused = false;
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
                )
                .child(
                    ghost_button(
                        "trust-keygen-cancel",
                        "Cancel",
                        tokens.text_secondary,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.keygen_open = false;
                        this.keygen_focused = false;
                        this.keygen_name_field.clear();
                        cx.notify();
                    })),
                )
                .child(
                    primary_cta_button("trust-keygen-submit", "Generate", tokens).on_click(
                        cx.listener(|this, _ev, _window, cx| {
                            let name = this.keygen_name_field.value.trim().to_string();
                            if name.is_empty() {
                                this.push_toast("Enter a key name before generating");
                                cx.notify();
                                return;
                            }
                            let key_type = if this.keygen_type_index == 0 {
                                "ed25519"
                            } else {
                                "rsa"
                            };
                            let comment = format!("{name}@bayesian-ssh");
                            this.core.trust.generate_ssh_key(
                                name.clone(),
                                key_type.to_string(),
                                comment,
                            );
                            this.keygen_name_field.clear();
                            this.keygen_open = false;
                            this.keygen_focused = false;
                            this.push_toast(format!("Generating {key_type} key '{name}'"));
                            cx.notify();
                        }),
                    ),
                ),
        )
        .into_any_element()
}
