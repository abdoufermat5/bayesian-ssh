//! Terminal & Logs settings: clipboard & mouse, typography & cursor, scrollback & safety, and multiplexer defaults.

mod clipboard_mouse;
mod scrollback_mux;
mod typography_cursor;

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

pub(super) use self::clipboard_mouse::render_clipboard_mouse_card;
pub(super) use self::scrollback_mux::{render_mux_card, render_scrollback_safety_card};
pub(super) use self::typography_cursor::render_typography_cursor_card;
use crate::app::BsshWorkspace;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_selectable_card(
    id: (&'static str, usize),
    label: &'static str,
    summary: &'static str,
    is_active: bool,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
    on_select: impl Fn(&mut BsshWorkspace) + 'static,
) -> AnyElement {
    let hover_wash = tokens.hover_wash();
    div()
        .id(id)
        .flex()
        .flex_col()
        .flex_1()
        .min_w(px(195.0))
        .p(px(13.0))
        .gap(px(5.0))
        .rounded(px(10.0))
        .bg(if is_active {
            tokens.bg_elevated
        } else {
            tokens.tint(tokens.bg_base, 0.50)
        })
        .border_1()
        .border_color(if is_active {
            tokens.accent_sage
        } else {
            tokens.border_subtle
        })
        .cursor_pointer()
        .hover(move |s| s.bg(hover_wash))
        .on_click(cx.listener(move |this, _ev, _window, cx| {
            on_select(this);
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
                        .font_family(FONT_MONO)
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if is_active {
                            tokens.accent_sage
                        } else {
                            tokens.text_primary
                        })
                        .child(label),
                )
                .when(is_active, |el| {
                    el.child(icon("check", 12.0, tokens.accent_sage))
                }),
        )
        .child(
            div()
                .text_size(px(10.5))
                .text_color(tokens.text_muted)
                .child(summary),
        )
        .into_any_element()
}
