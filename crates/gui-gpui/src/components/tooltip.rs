//! Lightweight theme-aware text tooltip view for icon-only buttons and indicators.

use gpui::{
    AnyView, App, Context, FontWeight, Render, Rgba, SharedString, Window, div, prelude::*, px,
};

use crate::theme_bridge::{FONT_UI, PaletteTokens};

/// Simple floating text tooltip rendered by GPUI's native `.tooltip(...)` hook.
pub struct SimpleTooltip {
    text: SharedString,
    bg: Rgba,
    border: Rgba,
    fg: Rgba,
    is_light: bool,
}

impl Render for SimpleTooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .font_family(FONT_UI)
            .px(px(8.0))
            .py(px(4.5))
            .rounded(px(6.0))
            .bg(self.bg)
            .border_1()
            .border_color(self.border)
            .shadow(crate::theme_bridge::shadow_card_for_light(self.is_light))
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(self.fg)
            .whitespace_nowrap()
            .child(self.text.clone())
    }
}

/// Builds a GPUI tooltip factory closure styled with the active `PaletteTokens`.
pub fn text_tooltip(
    label: impl Into<SharedString>,
    tokens: &PaletteTokens,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text: SharedString = label.into();
    let is_light = tokens.is_light();
    let bg = if is_light {
        tokens.bg_surface
    } else {
        tokens.bg_elevated
    };
    let border = tokens.border_strong;
    let fg = tokens.text_primary;

    move |_window, cx| {
        let text = text.clone();
        cx.new(move |_| SimpleTooltip {
            text,
            bg,
            border,
            fg,
            is_light,
        })
        .into()
    }
}
