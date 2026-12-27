//! Shared header pill, crypto badge, and URI formatting helpers for Mission Control.

use bssh_gui_core::events::PqcBadge;
use bssh_gui_core::terminal::TerminalSessionSummary;
use gpui::{AnyElement, FontWeight, Rgba, div, prelude::*, px};

use crate::components::badges::status_dot;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn header_action_pill(
    id: &'static str,
    icon_name: &'static str,
    label: impl Into<String>,
    fg: Rgba,
    tokens: &PaletteTokens,
) -> gpui::Stateful<gpui::Div> {
    let hover_wash = tokens.hover_wash();
    let border_strong = tokens.border_strong;
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .h(px(26.0))
        .px(px(10.0))
        .rounded_full()
        .bg(tokens.tint(tokens.bg_elevated, 0.72))
        .border_1()
        .border_color(tokens.border_subtle)
        .cursor_pointer()
        .flex_shrink_0()
        .hover(move |s| s.bg(hover_wash).border_color(border_strong))
        .child(icon(icon_name, 12.0, fg))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg)
                .whitespace_nowrap()
                .child(label.into()),
        )
}

pub(super) fn compact_status_pill(
    label: String,
    accent: Rgba,
    tokens: &PaletteTokens,
) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.5))
        .h(px(21.0))
        .px(px(8.0))
        .rounded_full()
        .bg(tokens.tint(accent, 0.10))
        .border_1()
        .border_color(tokens.tint(accent, 0.32))
        .font_family(FONT_MONO)
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(accent)
        .whitespace_nowrap()
        .flex_shrink_0()
        .child(status_dot(accent, 4.5))
        .child(label)
        .into_any_element()
}

pub(super) fn session_crypto_pill(
    session: &TerminalSessionSummary,
    tokens: &PaletteTokens,
) -> (String, Rgba) {
    if session.host_uri.starts_with("local://") {
        return ("LOCAL PTY".to_string(), tokens.accent_sage);
    }
    match &session.pqc {
        PqcBadge::PostQuantum { algorithm } => {
            let label = if algorithm.is_empty()
                || algorithm.to_ascii_lowercase().contains("mlkem")
                || algorithm.to_ascii_lowercase().contains("ml-kem")
            {
                "PQ · ML-KEM-768".to_string()
            } else {
                format!("PQ · {algorithm}")
            };
            (label, tokens.status_ok)
        }
        PqcBadge::Classical { .. } => ("CL".to_string(), tokens.ai_amber),
        PqcBadge::Unknown => ("SSH".to_string(), tokens.text_muted),
    }
}

pub(super) fn strip_uri_scheme(uri: &str) -> String {
    uri.split_once("://")
        .map(|(_, rest)| rest.to_string())
        .unwrap_or_else(|| uri.to_string())
}
