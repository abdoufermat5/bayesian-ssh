//! Categorized keyboard shortcuts reference modal (`OverlayKind::Shortcuts`).

use bssh_gui_core::events::OverlayKind;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::overlay_card;
use crate::app::BsshWorkspace;
use crate::components::badges::{icon_button, key_cap, section_eyebrow};
use crate::theme_bridge::{PaletteTokens, icon};

struct ShortcutRow {
    keys: &'static [&'static str],
    description: &'static str,
}

struct ShortcutGroup {
    title: &'static str,
    icon_name: &'static str,
    rows: &'static [ShortcutRow],
}

const GROUPS: &[ShortcutGroup] = &[
    ShortcutGroup {
        title: "NAVIGATION",
        icon_name: "globe",
        rows: &[
            ShortcutRow {
                keys: &["^K"],
                description: "Open Spotlight Command Palette",
            },
            ShortcutRow {
                keys: &["^B"],
                description: "Toggle workspace sidebar / dock",
            },
            ShortcutRow {
                keys: &["^1", "–", "^7"],
                description: "Switch between Canvas, Focus, Fleet, Files, AI Jail, Trust, Replay",
            },
            ShortcutRow {
                keys: &["^,"],
                description: "Open Settings & Workspace customization",
            },
            ShortcutRow {
                keys: &["Esc"],
                description: "Close active overlay, modal, or confirmation dialog",
            },
        ],
    },
    ShortcutGroup {
        title: "TERMINAL",
        icon_name: "terminal",
        rows: &[
            ShortcutRow {
                keys: &["^T"],
                description: "Spawn new local PTY shell tab",
            },
            ShortcutRow {
                keys: &["^W"],
                description: "Close active terminal session",
            },
            ShortcutRow {
                keys: &["^⇧D"],
                description: "Detach active session into standalone window",
            },
            ShortcutRow {
                keys: &["^⇧C"],
                description: "Copy selected terminal text",
            },
            ShortcutRow {
                keys: &["^⇧V"],
                description: "Paste clipboard (prompts on multi-line paste if enabled)",
            },
        ],
    },
    ShortcutGroup {
        title: "OVERLAYS & TOOLS",
        icon_name: "sliders",
        rows: &[
            ShortcutRow {
                keys: &["^K", "→", "Tunnels"],
                description: "Open SSH Tunnels drawer (-L / -R / -D)",
            },
            ShortcutRow {
                keys: &["^K", "→", "Snippets"],
                description: "Open Snippets & Runbooks CRUD drawer",
            },
            ShortcutRow {
                keys: &["^K", "→", "PQ Only"],
                description: "Filter Spotlight hosts to post-quantum handshakes",
            },
            ShortcutRow {
                keys: &["^K", "→", "Shortcuts"],
                description: "Show this keyboard shortcuts reference",
            },
        ],
    },
    ShortcutGroup {
        title: "AI & PAIR OPS",
        icon_name: "users",
        rows: &[
            ShortcutRow {
                keys: &["^6"],
                description: "Open AI Jail Gate for reviewing proposed commands",
            },
            ShortcutRow {
                keys: &["^K", "→", "Pair Ops"],
                description: "Open Zero-Knowledge E2E Pair Ops room modal",
            },
            ShortcutRow {
                keys: &["Revoke"],
                description: "Immediately revoke all co-pilot write leases in Pair Ops",
            },
        ],
    },
];

pub(super) fn render_shortcuts_modal(
    _ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mut list = div()
        .id("shortcuts-modal-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(16.0))
        .gap(px(14.0))
        .overflow_y_scroll();

    for group in GROUPS {
        let mut card = div()
            .flex()
            .flex_col()
            .p(px(12.0))
            .gap(px(8.0))
            .rounded(px(10.0))
            .bg(tokens.bg_surface)
            .border_1()
            .border_color(tokens.border_subtle)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .pb(px(2.0))
                    .child(icon(group.icon_name, 12.5, tokens.accent_sage))
                    .child(section_eyebrow(group.title, tokens)),
            );

        for row in group.rows {
            let mut key_group = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .flex_shrink_0();
            for key in row.keys {
                if *key == "→" || *key == "–" {
                    key_group = key_group.child(
                        div()
                            .text_size(px(10.5))
                            .text_color(tokens.text_muted)
                            .child(*key),
                    );
                } else {
                    key_group = key_group.child(key_cap(key, tokens));
                }
            }

            card = card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .py(px(3.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(tokens.text_secondary)
                            .min_w_0()
                            .child(row.description),
                    )
                    .child(key_group),
            );
        }

        list = list.child(card);
    }

    overlay_card(tokens, 560.0)
        .id("shortcuts-modal-card")
        .on_click(|_ev, _window, _cx| {})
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
                        .items_center()
                        .gap(px(8.0))
                        .child(icon("sliders", 14.0, tokens.accent_sage))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_primary)
                                .child("Keyboard Shortcuts"),
                        ),
                )
                .child(
                    icon_button("shortcuts-close", "x", tokens.text_secondary, tokens).on_click(
                        cx.listener(|this, _ev, window, cx| {
                            this.core.set_overlay(OverlayKind::None);
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        }),
                    ),
                ),
        )
        .child(list)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(16.0))
                .py(px(8.0))
                .border_t_1()
                .border_color(tokens.border_subtle)
                .bg(tokens.bg_surface)
                .text_size(px(10.5))
                .text_color(tokens.text_muted)
                .child("On macOS, ^ represents Cmd (⌘) for global bindings")
                .child("Press Esc to close"),
        )
        .into_any_element()
}
