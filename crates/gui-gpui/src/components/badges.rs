//! Quiet-luxury badges, chips, buttons, keycaps, and sculpted card primitives.

use bssh_gui_core::events::PqcBadge;
use gpui::{AnyElement, Div, ElementId, FontWeight, Rgba, Stateful, div, prelude::*, px};

use crate::theme_bridge::{FONT_MONO, PaletteTokens, shadow_card};

/// Compact `PQ` (forest sage), `CL` (warm sand-ochre), or `--` cryptographic posture badge.
pub fn pqc_badge(badge: &PqcBadge, tokens: &PaletteTokens) -> AnyElement {
    let fg = match badge {
        PqcBadge::PostQuantum { .. } => tokens.status_ok,
        PqcBadge::Classical { .. } => tokens.ai_amber,
        PqcBadge::Unknown => tokens.text_muted,
    };
    let label = badge.short_tag();

    div()
        .flex()
        .items_center()
        .gap_1()
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(5.0))
        .bg(tokens.tint(fg, 0.14))
        .border_1()
        .border_color(tokens.tint(fg, 0.36))
        .font_family(FONT_MONO)
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .child(status_dot(fg, 5.0))
        .child(label)
        .into_any_element()
}

/// Source infrastructure badge (`SSH`, `PVE`, `vSphere`, `K8s`, `Docker`, `AWS SSM`).
pub fn source_badge(source: &str, tokens: &PaletteTokens) -> AnyElement {
    let upper = source.to_ascii_uppercase();
    let (display, accent) = if upper.contains("PVE") || upper.contains("PROXMOX") {
        ("PVE", tokens.accent_sage)
    } else if upper.contains("VSPHERE") || upper.contains("VMWARE") {
        ("vSphere", tokens.accent_steel)
    } else if upper.contains("K8S") || upper.contains("KUBERNETES") {
        ("K8s", tokens.accent_steel)
    } else if upper.contains("DOCKER") {
        ("Docker", tokens.accent_sage)
    } else if upper.contains("SSM") || upper.contains("AWS") {
        ("AWS SSM", tokens.ai_amber)
    } else {
        ("SSH", tokens.text_secondary)
    };

    div()
        .flex()
        .items_center()
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(5.0))
        .bg(tokens.tint(accent, 0.12))
        .border_1()
        .border_color(tokens.tint(accent, 0.28))
        .font_family(FONT_MONO)
        .text_size(px(10.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(accent)
        .child(display)
        .into_any_element()
}

/// Semantic risk badge for Snippets and AI Jail proposals.
pub fn risk_badge(risk: &str, tokens: &PaletteTokens) -> AnyElement {
    let lower = risk.to_ascii_lowercase();
    let (label, color) =
        if lower.contains("crit") || lower.contains("high") || lower.contains("danger") {
            ("HIGH RISK", tokens.status_err)
        } else if lower.contains("med") || lower.contains("warn") || lower.contains("write") {
            ("ELEVATED", tokens.ai_amber)
        } else {
            ("SAFE", tokens.status_ok)
        };

    div()
        .flex()
        .items_center()
        .gap_1()
        .px(px(7.0))
        .py(px(2.0))
        .rounded(px(5.0))
        .bg(tokens.tint(color, 0.14))
        .border_1()
        .border_color(tokens.tint(color, 0.34))
        .font_family(FONT_MONO)
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(status_dot(color, 5.0))
        .child(label)
        .into_any_element()
}

/// Crisp circular status indicator dot.
pub fn status_dot(color: Rgba, diameter_px: f32) -> Div {
    div()
        .w(px(diameter_px))
        .h(px(diameter_px))
        .rounded_full()
        .flex_shrink_0()
        .bg(color)
}

/// Neutral pill chip for metadata, environments, and read-only telemetry.
pub fn pill_chip(label: impl Into<String>, fg: Rgba, tokens: &PaletteTokens) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1()
        .px(px(8.0))
        .py(px(3.0))
        .rounded_full()
        .bg(tokens.tint(fg, 0.10))
        .border_1()
        .border_color(tokens.tint(fg, 0.24))
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .whitespace_nowrap()
        .child(label.into())
}

/// Monospace keyboard shortcut cap (`^K`, `Esc`, `^1`).
pub fn key_cap(label: &'static str, tokens: &PaletteTokens) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .px(px(5.0))
        .py(px(1.5))
        .rounded(px(4.0))
        .bg(tokens.tint(tokens.text_primary, 0.08))
        .border_1()
        .border_color(tokens.border_subtle)
        .font_family(FONT_MONO)
        .text_size(px(10.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(tokens.text_muted)
        .child(label)
}

/// Uppercase muted section eyebrow label used across Spatial Canvas panels.
pub fn section_eyebrow(label: &'static str, tokens: &PaletteTokens) -> Div {
    div()
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(tokens.text_muted)
        .whitespace_nowrap()
        .child(label)
}

/// Translucent sculpted surface card with 1px specular border rim and soft elevation.
pub fn sculpted_card(tokens: &PaletteTokens) -> Div {
    div()
        .bg(tokens.bg_surface)
        .border_1()
        .border_color(tokens.border_subtle)
        .rounded(px(14.0))
        .shadow(shadow_card())
}

/// Alabaster Monochrome primary CTA button (`#E8ECF1` bg + `#0B0D11` text in Aether Night).
pub fn primary_cta_button(
    id: impl Into<ElementId>,
    label: impl Into<String>,
    tokens: &PaletteTokens,
) -> Stateful<Div> {
    let hover_bg = tokens.tint(tokens.cta_bg, 0.90);
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap_1()
        .px(px(12.0))
        .py(px(6.0))
        .rounded(px(8.0))
        .bg(tokens.cta_bg)
        .border_1()
        .border_color(tokens.tint(tokens.cta_bg, 0.95))
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(tokens.cta_fg)
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .child(label.into())
}

/// Subtle ghost / secondary action button framed by a 1px hairline border.
pub fn ghost_button(
    id: impl Into<ElementId>,
    label: impl Into<String>,
    fg: Rgba,
    tokens: &PaletteTokens,
) -> Stateful<Div> {
    let hover_bg = tokens.hover_wash();
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap_1()
        .px(px(10.0))
        .py(px(5.0))
        .rounded(px(8.0))
        .bg(tokens.tint(fg, 0.06))
        .border_1()
        .border_color(tokens.tint(fg, 0.22))
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .child(label.into())
}

/// Semantic tinted action button (e.g., Approve/Deny, Grant/Revoke Input).
pub fn tinted_button(
    id: impl Into<ElementId>,
    label: impl Into<String>,
    accent: Rgba,
    tokens: &PaletteTokens,
) -> Stateful<Div> {
    let hover_bg = tokens.tint(accent, 0.24);
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap_1()
        .px(px(11.0))
        .py(px(5.0))
        .rounded(px(8.0))
        .bg(tokens.tint(accent, 0.14))
        .border_1()
        .border_color(tokens.tint(accent, 0.42))
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(accent)
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .child(label.into())
}
