//! Floating dock (deck) item ordering and pin builder card.

use bssh_gui_core::settings_store::{DockItemId, EnabledModules};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::super::render_switch_row;
use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, pill_chip, sculpted_card, section_eyebrow};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

fn dock_item_meta(item: DockItemId) -> (&'static str, &'static str) {
    match item {
        DockItemId::Canvas => ("Canvas", "terminal"),
        DockItemId::Focus => ("Focus", "columns"),
        DockItemId::Fleet => ("Fleet", "globe"),
        DockItemId::Files => ("Files", "folder"),
        DockItemId::Tunnels => ("Tunnels", "network"),
        DockItemId::Snippets => ("Snippets", "zap"),
        DockItemId::PairOps => ("Pair Ops", "users"),
        DockItemId::AiJail => ("AI Jail", "cpu"),
        DockItemId::Trust => ("Trust", "shield"),
        DockItemId::Replay => ("Replay", "play"),
        DockItemId::Scheduler => ("Scheduler", "clock"),
        DockItemId::Settings => ("Settings", "settings"),
    }
}

fn is_dock_item_module_enabled(item: DockItemId, modules: &EnabledModules) -> bool {
    match item {
        DockItemId::Canvas | DockItemId::Focus | DockItemId::Fleet | DockItemId::Settings => true,
        DockItemId::Files => modules.files,
        DockItemId::Tunnels => modules.tunnels,
        DockItemId::Snippets => modules.snippets,
        DockItemId::PairOps => modules.pair_ops,
        DockItemId::AiJail => modules.ai_jail,
        DockItemId::Trust => modules.trust,
        DockItemId::Replay => modules.replay,
        DockItemId::Scheduler => modules.scheduler,
    }
}

pub(in crate::views::settings) fn render_dock_builder_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let effective = ws.core.settings.effective_dock_items();
    let effective_len = effective.len();
    let modules = &ws.core.settings.modules;

    let mut list = div().flex().flex_col().gap(px(6.0)).w_full();
    for (idx, item) in DockItemId::ALL.into_iter().enumerate() {
        if !is_dock_item_module_enabled(item, modules) {
            continue;
        }
        let (label, icon_name) = dock_item_meta(item);
        let pinned = ws.core.settings.is_pinned_in_dock(item);
        let pos = effective.iter().position(|x| *x == item);
        let can_left = pos.is_some_and(|p| p > 0);
        let can_right = pos.is_some_and(|p| p + 1 < effective_len);
        let order_label = pos.map_or_else(|| "—".to_string(), |p| format!("#{}", p + 1));

        list = list.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(12.0))
                .py(px(8.0))
                .gap(px(10.0))
                .rounded(px(9.0))
                .bg(tokens.tint(tokens.bg_base, 0.50))
                .border_1()
                .border_color(if pinned {
                    tokens.tint(tokens.accent_sage, 0.30)
                } else {
                    tokens.border_subtle
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(9.0))
                        .min_w_0()
                        .child(icon(
                            icon_name,
                            14.0,
                            if pinned {
                                tokens.accent_sage
                            } else {
                                tokens.text_muted
                            },
                        ))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if pinned {
                                    tokens.text_primary
                                } else {
                                    tokens.text_secondary
                                })
                                .child(label),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.0))
                                .text_color(tokens.text_muted)
                                .child(order_label),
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
                                ("dock-move-left", idx),
                                "←",
                                if can_left {
                                    tokens.text_primary
                                } else {
                                    tokens.text_muted
                                },
                                tokens,
                            )
                            .when(can_left, |el| {
                                el.on_click(cx.listener(move |this, _ev, _window, cx| {
                                    this.core.settings.move_dock_item(item, -1);
                                    this.persist_settings();
                                    cx.notify();
                                }))
                            }),
                        )
                        .child(
                            ghost_button(
                                ("dock-move-right", idx),
                                "→",
                                if can_right {
                                    tokens.text_primary
                                } else {
                                    tokens.text_muted
                                },
                                tokens,
                            )
                            .when(can_right, |el| {
                                el.on_click(cx.listener(move |this, _ev, _window, cx| {
                                    this.core.settings.move_dock_item(item, 1);
                                    this.persist_settings();
                                    cx.notify();
                                }))
                            }),
                        )
                        .child(
                            ghost_button(
                                ("dock-pin-item", idx),
                                if pinned { "Pinned" } else { "Pin" },
                                if pinned {
                                    tokens.accent_sage
                                } else {
                                    tokens.text_secondary
                                },
                                tokens,
                            )
                            .on_click(cx.listener(
                                move |this, _ev, _window, cx| {
                                    this.core.settings.toggle_dock_item(item);
                                    this.persist_settings();
                                    cx.notify();
                                },
                            )),
                        ),
                ),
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
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(icon("dock-in", 14.0, tokens.accent_steel))
                        .child(section_eyebrow("FLOATING DOCK (DECK) BUILDER", tokens)),
                )
                .child(pill_chip(
                    format!("{effective_len} pinned"),
                    tokens.accent_sage,
                    tokens,
                )),
        )
        .child(render_switch_row(
            "dock-always-expanded-toggle",
            "Keep Dock Pinned Open",
            "Stay expanded above the stage instead of collapsing to the bottom pill on idle.",
            ws.core.settings.dock_always_expanded,
            tokens,
            cx,
            |this| {
                let next = !this.core.settings.dock_always_expanded;
                this.core.settings.dock_always_expanded = next;
                this.dock_hovered = next;
                this.motion
                    .dock_expand
                    .set_target(if next { 1.0 } else { 0.0 });
                this.persist_settings();
                this.wake_animations();
            },
        ))
        .child(list)
        .into_any_element()
}
