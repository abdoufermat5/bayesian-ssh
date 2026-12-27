//! Contextual find, broadcast, pair-ops, divergence, and OSC 133 strips for Focus view.

use bssh_gui_core::osc::CommandBlock;
use bssh_gui_core::pair_ops::PeerRole;
use gpui::{AnyElement, ClipboardItem, Context, FontWeight, div, prelude::*, px};
use uuid::Uuid;

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, icon_button, pill_chip, section_eyebrow, status_dot, tinted_button,
};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, hex_alpha, icon};

pub(super) fn render_find_strip(
    ws: &BsshWorkspace,
    active_id: Option<Uuid>,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let query = &ws.term_find_field.value;
    let match_count = if query.is_empty() {
        0
    } else {
        active_id
            .map(|sid| ws.core.search_terminal_lines(sid, query).len())
            .unwrap_or(0)
    };

    let count_label = if query.is_empty() {
        "Type to search".to_string()
    } else if match_count == 1 {
        "1 match".to_string()
    } else {
        format!("{match_count} matches")
    };

    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(12.0))
        .bg(tokens.bg_surface)
        .border_1()
        .border_color(tokens.border_subtle)
        .flex_shrink_0()
        .child(
            div().flex_1().min_w_0().child(
                render_text_field(
                    "focus-find-input",
                    &ws.term_find_field,
                    ws.term_find_focused,
                    Some("search"),
                    tokens,
                )
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.term_find_focused = true;
                    cx.notify();
                })),
            ),
        )
        .child(div().font_family(FONT_MONO).child(pill_chip(
            count_label,
            if match_count > 0 {
                tokens.accent_sage
            } else {
                tokens.text_muted
            },
            tokens,
        )))
        .child(
            icon_button("focus-find-close", "x", tokens.text_secondary, tokens).on_click(
                cx.listener(|this, _ev, window, cx| {
                    this.term_find_open = false;
                    this.term_find_focused = false;
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }),
            ),
        )
        .into_any_element()
}

pub(super) fn render_osc_command_strip(
    cmd: &CommandBlock,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let failed = cmd.exit_code.unwrap_or(0) != 0;
    let status_color = if failed {
        tokens.status_err
    } else {
        tokens.status_ok
    };
    let exit_label = match cmd.exit_code {
        Some(0) => "exit 0".to_string(),
        Some(code) => format!("exit {code}"),
        None => "running".to_string(),
    };
    let cmd_copy = cmd.command.clone();
    let out_copy = cmd.output_tail.clone();

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(12.0))
        .py(px(6.0))
        .gap(px(10.0))
        .rounded(px(10.0))
        .bg(if failed {
            hex_alpha(0xC47070, 0.10)
        } else {
            tokens.bg_surface
        })
        .border_1()
        .border_color(if failed {
            tokens.tint(tokens.status_err, 0.34)
        } else {
            tokens.border_subtle
        })
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .child(status_dot(status_color, 5.0))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(status_color)
                        .whitespace_nowrap()
                        .child(exit_label),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(tokens.text_secondary)
                        .truncate()
                        .child(cmd.command.clone()),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .flex_shrink_0()
                .child(
                    ghost_button(
                        "focus-osc-copy-cmd",
                        "Copy Cmd",
                        tokens.text_secondary,
                        tokens,
                    )
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(cmd_copy.clone()));
                        this.push_toast("Copied last command");
                        cx.notify();
                    })),
                )
                .child(
                    tinted_button("focus-osc-copy-out", "Copy Out", tokens.accent_sage, tokens)
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(out_copy.clone()));
                            this.push_toast("Copied last command output");
                            cx.notify();
                        })),
                ),
        )
        .into_any_element()
}

pub(super) fn render_broadcast_strip(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let locked = !ws.core.broadcast.is_prod_unlocked() && ws.broadcast_prod_locked;

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(12.0))
        .py(px(7.0))
        .rounded(px(12.0))
        .bg(hex_alpha(0xC2995E, 0.10))
        .border_1()
        .border_color(tokens.tint(tokens.ai_amber, 0.35))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(icon("radio", 13.0, tokens.ai_amber))
                .child(section_eyebrow("MULTI-PANE BROADCAST ACTIVE", tokens))
                .child(pill_chip(
                    if locked {
                        "prod LOCKED"
                    } else {
                        "prod UNLOCKED"
                    },
                    if locked {
                        tokens.ai_amber
                    } else {
                        tokens.status_err
                    },
                    tokens,
                )),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    tinted_button(
                        "broadcast-lock-toggle",
                        if locked {
                            "Unlock prod"
                        } else {
                            "Re-Lock prod"
                        },
                        if locked {
                            tokens.ai_amber
                        } else {
                            tokens.status_ok
                        },
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, window, cx| {
                        this.broadcast_prod_locked = !this.broadcast_prod_locked;
                        if this.broadcast_prod_locked {
                            this.core.broadcast.lock_prod();
                        } else {
                            this.core.broadcast.unlock_prod("UNLOCK PROD");
                        }
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    })),
                )
                .child(
                    ghost_button(
                        "broadcast-stop",
                        "Stop Broadcast",
                        tokens.text_secondary,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, window, cx| {
                        this.core.set_broadcast_active(false);
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    })),
                ),
        )
        .into_any_element()
}

pub(super) fn render_pair_ops_strip(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let pair_write = ws
        .core
        .pair_ops
        .state()
        .peers
        .iter()
        .any(|p| matches!(p.role, PeerRole::CoPilot { .. }));

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(12.0))
        .py(px(7.0))
        .rounded(px(12.0))
        .bg(tokens.card_bg())
        .border_1()
        .border_color(tokens.tint(tokens.accent_sage, 0.35))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(icon("users", 13.0, tokens.accent_sage))
                .child(section_eyebrow("PAIR OPS E2E LIVE", tokens))
                .child(pill_chip(
                    if pair_write {
                        "Co-Pilot Write"
                    } else {
                        "Read-Only"
                    },
                    if pair_write {
                        tokens.ai_amber
                    } else {
                        tokens.accent_sage
                    },
                    tokens,
                )),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    tinted_button(
                        "focus-pair-grant",
                        "Grant 5m Input",
                        tokens.accent_sage,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        let peer_ids: Vec<_> = this
                            .core
                            .pair_ops
                            .state()
                            .peers
                            .iter()
                            .map(|p| p.device_id)
                            .collect();
                        for peer_id in peer_ids {
                            this.core
                                .pair_ops
                                .grant_input(peer_id, chrono::Duration::minutes(5));
                        }
                        cx.notify();
                    })),
                )
                .child(
                    tinted_button(
                        "focus-pair-revoke",
                        "Revoke Input",
                        tokens.status_err,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.core.pair_ops.revoke_all_input();
                        cx.notify();
                    })),
                ),
        )
        .into_any_element()
}

pub(super) fn render_divergence_banner(
    baseline: String,
    divergent_count: usize,
    tokens: &PaletteTokens,
    _cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(7.0))
        .rounded(px(12.0))
        .bg(hex_alpha(0xC47070, 0.12))
        .border_1()
        .border_color(tokens.tint(tokens.status_err, 0.38))
        .flex_shrink_0()
        .child(status_dot(tokens.status_err, 6.0))
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(11.0))
                .text_color(tokens.text_primary)
                .child(format!(
                    "{divergent_count} pane(s) diverged from baseline {baseline}"
                )),
        )
        .into_any_element()
}
