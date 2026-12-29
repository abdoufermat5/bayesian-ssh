//! API key input row (keyring/vault + optional env var) and provider card footer actions.

use bayesian_ssh::services::ai::synthesis::ApiKeyStatus;
use gpui::{AnyElement, Context, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, pill_chip, primary_cta_button};
use crate::components::text_input::{render_secret_field, render_text_field};
use crate::theme_bridge::PaletteTokens;

pub(super) fn render_api_key_row(
    ws: &BsshWorkspace,
    has_stored_key: bool,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(px(10.0))
        .w_full()
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(260.0))
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child("API Key (stored encrypted in OS keyring / vault)"),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div().flex_1().min_w_0().child(
                                render_secret_field(
                                    "settings-llm-api-key",
                                    &ws.llm_fields[2],
                                    ws.llm_active_field == Some(2),
                                    Some("key"),
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    |this, _ev, window, cx| {
                                        this.llm_active_field = Some(2);
                                        this.llm_model_filter_focused = false;
                                        this.timezone_custom_focused = false;
                                        this.terminal_font_focused = false;
                                        this.vault_passphrase_focused = false;
                                        this.vault_secret_focused = false;
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    },
                                )),
                            ),
                        )
                        .when(has_stored_key, |el| {
                            el.child(
                                ghost_button(
                                    "settings-llm-clear-key",
                                    "Clear Key",
                                    tokens.status_err,
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    |this, _ev, _window, cx| {
                                        this.clear_llm_stored_key();
                                        cx.notify();
                                    },
                                )),
                            )
                        }),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .w(px(230.0))
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child("Or Env Var Name (optional)"),
                )
                .child(
                    render_text_field(
                        "settings-llm-env",
                        &ws.llm_fields[3],
                        ws.llm_active_field == Some(3),
                        Some("terminal"),
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, window, cx| {
                        this.llm_active_field = Some(3);
                        this.llm_model_filter_focused = false;
                        this.timezone_custom_focused = false;
                        this.terminal_font_focused = false;
                        this.vault_passphrase_focused = false;
                        this.vault_secret_focused = false;
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    })),
                ),
        )
        .into_any_element()
}

pub(super) fn render_provider_footer(
    live_key_status: Option<ApiKeyStatus>,
    test_busy: bool,
    last_test: Option<(bool, String)>,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mut footer_left = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.0));
    if let Some(status) = live_key_status {
        let ready = status.is_ready();
        footer_left = footer_left.child(pill_chip(
            status.badge_label(),
            if ready {
                tokens.status_ok
            } else {
                tokens.status_err
            },
            tokens,
        ));
    }
    if test_busy {
        footer_left = footer_left.child(pill_chip("Testing connection…", tokens.ai_amber, tokens));
    } else if let Some((ok, msg)) = last_test {
        footer_left = footer_left.child(pill_chip(
            msg,
            if ok {
                tokens.status_ok
            } else {
                tokens.status_err
            },
            tokens,
        ));
    }

    let test_btn = if test_busy {
        ghost_button(
            "settings-llm-test-btn",
            "Testing…",
            tokens.text_muted,
            tokens,
        )
        .cursor_default()
        .into_any_element()
    } else {
        ghost_button(
            "settings-llm-test-btn",
            "Test Connection",
            tokens.text_primary,
            tokens,
        )
        .on_click(cx.listener(|this, _ev, _window, cx| {
            if this.save_llm_provider_settings() {
                this.core.ai_control.test_llm_connection_async();
            }
            cx.notify();
        }))
        .into_any_element()
    };

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .pt(px(6.0))
        .border_t_1()
        .border_color(tokens.border_subtle)
        .child(footer_left)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(test_btn)
                .child(
                    primary_cta_button("settings-llm-save-btn", "Save Provider", tokens).on_click(
                        cx.listener(|this, _ev, _window, cx| {
                            if this.save_llm_provider_settings() {
                                this.llm_active_field = None;
                            }
                            cx.notify();
                        }),
                    ),
                ),
        )
        .into_any_element()
}
