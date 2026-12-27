//! Security settings: Post-Quantum Cryptography (PQC) transport policy selector.

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{pill_chip, sculpted_card, section_eyebrow};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, PqcPolicy, icon};

pub(super) fn render_security_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mut policy_row = div().flex().flex_row().gap(px(10.0)).w_full();
    for (idx, policy) in PqcPolicy::ALL.into_iter().enumerate() {
        let is_active = ws.pqc_policy == policy;
        let hover_wash = tokens.hover_wash();
        policy_row = policy_row.child(
            div()
                .id(("settings-pqc-policy", idx))
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .p(px(14.0))
                .gap(px(6.0))
                .rounded(px(11.0))
                .bg(if is_active {
                    tokens.bg_elevated
                } else {
                    tokens.tint(tokens.bg_base, 0.50)
                })
                .border_1()
                .border_color(if is_active {
                    tokens.status_ok
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.pqc_policy = policy;
                    this.persist_settings();
                    this.push_toast(format!("PQC policy set to {}", policy.label()));
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(icon(
                                    "shield",
                                    13.0,
                                    if is_active {
                                        tokens.status_ok
                                    } else {
                                        tokens.text_muted
                                    },
                                ))
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if is_active {
                                            tokens.status_ok
                                        } else {
                                            tokens.text_primary
                                        })
                                        .child(policy.label()),
                                ),
                        )
                        .child(if is_active {
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .px(px(7.0))
                                .py(px(2.0))
                                .rounded_full()
                                .bg(tokens.tint(tokens.status_ok, 0.14))
                                .border_1()
                                .border_color(tokens.tint(tokens.status_ok, 0.36))
                                .child(icon("check", 10.5, tokens.status_ok))
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(9.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.status_ok)
                                        .child("ACTIVE"),
                                )
                                .into_any_element()
                        } else {
                            div().into_any_element()
                        }),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(tokens.text_secondary)
                        .child(policy.summary()),
                ),
        );
    }

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .p(px(18.0))
        .gap(px(14.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(icon("shield", 14.0, tokens.status_ok))
                        .child(section_eyebrow("POST-QUANTUM TRANSPORT POLICY", tokens)),
                )
                .child(pill_chip("mlkem768x25519-sha256", tokens.status_ok, tokens)),
        )
        .child(policy_row)
        .into_any_element()
}
