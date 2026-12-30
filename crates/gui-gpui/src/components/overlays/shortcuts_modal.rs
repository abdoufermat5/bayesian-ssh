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
                keys: &["Ctrl+Shift+P"],
                description: "Open Spotlight Command Palette (⌘K on macOS)",
            },
            ShortcutRow {
                keys: &["Ctrl+Shift+B"],
                description: "Toggle workspace sidebar / dock (⌘B on macOS)",
            },
            ShortcutRow {
                keys: &["Ctrl+1", "–", "Ctrl+8"],
                description: "Switch between Focus, Canvas, Fleet, Files, Trust, AI Jail, Replay, Scheduler",
            },
            ShortcutRow {
                keys: &["Ctrl+,"],
                description: "Open Settings & Workspace customization",
            },
            ShortcutRow {
                keys: &["Esc"],
                description: "Close active overlay, search bar, context menu, or dialog",
            },
        ],
    },
    ShortcutGroup {
        title: "TERMINAL",
        icon_name: "terminal",
        rows: &[
            ShortcutRow {
                keys: &["Ctrl+Shift+T"],
                description: "Spawn new local PTY shell tab (⌘T on macOS)",
            },
            ShortcutRow {
                keys: &["Ctrl+Shift+W"],
                description: "Close active terminal session (⌘W on macOS)",
            },
            ShortcutRow {
                keys: &["Ctrl+Shift+D"],
                description: "Detach / reattach active session popout window",
            },
            ShortcutRow {
                keys: &["Ctrl+Shift+C"],
                description: "Copy selected terminal text (⌘C on macOS)",
            },
            ShortcutRow {
                keys: &["Ctrl+Shift+V"],
                description: "Paste clipboard (prompts on multi-line paste if enabled)",
            },
            ShortcutRow {
                keys: &["Ctrl+Shift+F"],
                description: "Find in terminal scrollback (case-sensitive & regex)",
            },
            ShortcutRow {
                keys: &["Ctrl+Shift+A"],
                description: "Select all scrollback and visible terminal text",
            },
            ShortcutRow {
                keys: &["Ctrl+Shift+K"],
                description: "Clear terminal scrollback history",
            },
            ShortcutRow {
                keys: &["Ctrl+=", "Ctrl+-", "Ctrl+0"],
                description: "Zoom terminal font in / out / reset (or Ctrl+Wheel)",
            },
            ShortcutRow {
                keys: &["Shift+PgUp", "Shift+PgDn"],
                description: "Page through scrollback (Shift+Home / End for top / bottom)",
            },
            ShortcutRow {
                keys: &["Shift+Right-Click"],
                description: "Open terminal context menu (bypasses TUI mouse capture)",
            },
        ],
    },
    ShortcutGroup {
        title: "OVERLAYS & TOOLS",
        icon_name: "sliders",
        rows: &[
            ShortcutRow {
                keys: &["Ctrl+Shift+P", "→", "Tunnels"],
                description: "Open SSH Tunnels drawer (-L / -R / -D)",
            },
            ShortcutRow {
                keys: &["Ctrl+Shift+P", "→", "Snippets"],
                description: "Open Snippets & Runbooks CRUD drawer",
            },
            ShortcutRow {
                keys: &["Ctrl+Shift+P", "→", "PQ Only"],
                description: "Filter Spotlight hosts to post-quantum handshakes",
            },
            ShortcutRow {
                keys: &["Ctrl+Shift+P", "→", "Shortcuts"],
                description: "Show this keyboard shortcuts reference",
            },
        ],
    },
    ShortcutGroup {
        title: "AI & PAIR OPS",
        icon_name: "users",
        rows: &[
            ShortcutRow {
                keys: &["Ctrl+Shift+I"],
                description: "Open AI Assistant quick palette (⌘⇧I on macOS)",
            },
            ShortcutRow {
                keys: &["Ctrl+6"],
                description: "Open AI Jail Gate for reviewing proposed commands",
            },
            ShortcutRow {
                keys: &["Ctrl+Shift+P", "→", "Pair Ops"],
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
                .child("Raw Ctrl+T/W/B/K stay free for shells & TUIs · macOS uses ⌘")
                .child("Press Esc to close"),
        )
        .into_any_element()
}
