//! Command Palette (`^K`) overlay for host search, actions, and workspace switching.

mod list;
mod model;

pub(crate) use self::model::{collect_spotlight_entries, execute_spotlight_entry};

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use self::list::render_spotlight_list;
use super::overlay_card;
use crate::app::BsshWorkspace;
use crate::components::badges::key_cap;
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_spotlight_modal(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let pq_only = ws.spotlight_pq_only;
    let hover_wash = tokens.hover_wash();
    let list = render_spotlight_list(ws, tokens, cx);

    overlay_card(tokens, 620.0)
        .id("spotlight-modal-card")
        .on_click(|_ev, _window, cx| {
            cx.stop_propagation();
        })
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(12.0))
                .py(px(10.0))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .gap(px(8.0))
                .child(div().flex_1().min_w_0().child(render_text_field(
                    "spotlight-search-input",
                    &ws.spotlight_field,
                    true,
                    Some("search"),
                    tokens,
                )))
                .child(
                    div()
                        .id("spotlight-pq-filter")
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(if pq_only {
                            tokens.tint(tokens.status_ok, 0.20)
                        } else {
                            tokens.tint(tokens.text_primary, 0.05)
                        })
                        .border_1()
                        .border_color(if pq_only {
                            tokens.tint(tokens.status_ok, 0.50)
                        } else {
                            tokens.border_subtle
                        })
                        .cursor_pointer()
                        .flex_shrink_0()
                        .hover(move |s| s.bg(hover_wash))
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.spotlight_pq_only = !this.spotlight_pq_only;
                            this.spotlight_selected_index = 0;
                            cx.notify();
                        }))
                        .child(icon(
                            "shield",
                            11.5,
                            if pq_only {
                                tokens.status_ok
                            } else {
                                tokens.text_muted
                            },
                        ))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if pq_only {
                                    tokens.status_ok
                                } else {
                                    tokens.text_secondary
                                })
                                .child("PQ Only"),
                        ),
                )
                .child(key_cap("Esc", tokens)),
        )
        .child(list)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(14.0))
                .py(px(8.0))
                .border_t_1()
                .border_color(tokens.border_subtle)
                .bg(tokens.bg_surface)
                .text_size(px(10.5))
                .text_color(tokens.text_muted)
                .child("↑/↓ navigate · Enter to open selected item")
                .child("Actions & workspaces follow enabled modules"),
        )
        .into_any_element()
}
