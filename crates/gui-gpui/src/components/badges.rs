//! Quiet-luxury badges, chips, buttons, keycaps, and sculpted card primitives.

use bssh_gui_core::events::PqcBadge;
use gpui::{AnyElement, Div, ElementId, FontWeight, Rgba, Stateful, div, prelude::*, px};

use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, shadow_card};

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
        .gap(px(4.0))
        .h(px(20.0))
        .px(px(6.0))
        .rounded(px(5.0))
        .bg(tokens.tint(fg, 0.11))
        .border_1()
        .border_color(tokens.tint(fg, 0.28))
        .font_family(FONT_MONO)
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .whitespace_nowrap()
        .child(status_dot(fg, 4.5))
        .child(label)
        .into_any_element()
}

/// Source infrastructure badge for all 14 inventory provider kinds.
pub fn source_badge(source: &str, tokens: &PaletteTokens) -> AnyElement {
    let upper = source.trim().to_ascii_uppercase();
    let (display, accent) = if upper.contains("PVE") || upper.contains("PROXMOX") {
        ("PVE", tokens.accent_sage)
    } else if upper.contains("VSPHERE")
        || upper.contains("VMWARE")
        || upper.contains("VCENTER")
        || upper.contains("ESXI")
    {
        ("vSphere", tokens.accent_steel)
    } else if upper.contains("SSM") {
        ("AWS SSM", tokens.ai_amber)
    } else if upper.contains("AWS") || upper == "EC2" {
        ("AWS", tokens.ai_amber)
    } else if upper.contains("GCP") || upper.contains("GCE") {
        ("GCP", tokens.accent_steel)
    } else if upper.contains("AZURE") {
        ("Azure", tokens.accent_steel)
    } else if upper.contains("HETZNER") || upper.contains("HCLOUD") {
        ("Hetzner", tokens.ai_amber)
    } else if upper.contains("DIGITALOCEAN") || upper == "DO" {
        ("DO", tokens.accent_steel)
    } else if upper.contains("K8S") || upper.contains("KUBERNETES") {
        ("K8s", tokens.accent_steel)
    } else if upper.contains("DOCKER") || upper.contains("PODMAN") {
        ("Docker", tokens.accent_sage)
    } else if upper.contains("TAILSCALE") || upper == "TS" {
        ("TS", tokens.accent_sage)
    } else if upper.contains("ANSIBLE") {
        ("Ansible", tokens.ai_amber)
    } else if upper.contains("TERRAFORM") || upper == "TF" {
        ("TF", tokens.accent_steel)
    } else if upper.contains("SSH CONFIG")
        || upper.contains("SSH-CONFIG")
        || upper.contains("SSH_CONFIG")
        || upper.contains("SSH CFG")
    {
        ("SSH Cfg", tokens.text_secondary)
    } else if upper.contains("TEAM") {
        ("Team", tokens.accent_sage)
    } else {
        ("SSH", tokens.text_secondary)
    };

    div()
        .flex()
        .items_center()
        .h(px(20.0))
        .px(px(6.0))
        .rounded(px(5.0))
        .bg(tokens.tint(accent, 0.10))
        .border_1()
        .border_color(tokens.tint(accent, 0.24))
        .font_family(FONT_MONO)
        .text_size(px(10.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(accent)
        .whitespace_nowrap()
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
        .gap(px(4.5))
        .h(px(20.0))
        .px(px(6.5))
        .rounded(px(5.0))
        .bg(tokens.tint(color, 0.11))
        .border_1()
        .border_color(tokens.tint(color, 0.30))
        .font_family(FONT_MONO)
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .whitespace_nowrap()
        .child(status_dot(color, 4.5))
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

/// Neutral architectural tag chip for metadata, environments, and read-only telemetry.
pub fn pill_chip(label: impl Into<String>, fg: Rgba, tokens: &PaletteTokens) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .h(px(22.0))
        .px(px(7.5))
        .rounded(px(6.0))
        .bg(tokens.tint(fg, 0.08))
        .border_1()
        .border_color(tokens.tint(fg, 0.20))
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
        .h(px(18.0))
        .min_w(px(18.0))
        .px(px(5.0))
        .rounded(px(4.5))
        .bg(tokens.tint(tokens.text_primary, 0.06))
        .border_1()
        .border_color(tokens.border_subtle)
        .font_family(FONT_MONO)
        .text_size(px(10.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(tokens.text_muted)
        .whitespace_nowrap()
        .child(label)
}

/// Uppercase muted section eyebrow label used across Spatial Canvas panels.
pub fn section_eyebrow(label: &'static str, tokens: &PaletteTokens) -> Div {
    div()
        .text_size(px(10.5))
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
        .rounded(px(10.0))
        .shadow(shadow_card())
}

/// Alabaster Monochrome primary CTA button (`#E8ECF1` bg + `#0B0D11` text in Aether Night).
pub fn primary_cta_button(
    id: impl Into<ElementId>,
    label: impl Into<String>,
    tokens: &PaletteTokens,
) -> Stateful<Div> {
    let hover_bg = tokens.tint(tokens.cta_bg, 0.88);
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .h(px(30.0))
        .px(px(12.0))
        .rounded(px(7.0))
        .bg(tokens.cta_bg)
        .border_1()
        .border_color(tokens.tint(tokens.cta_bg, 0.96))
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
    let hover_border = tokens.border_strong;
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.0))
        .h(px(28.0))
        .px(px(10.0))
        .rounded(px(6.0))
        .bg(tokens.tint(fg, 0.04))
        .border_1()
        .border_color(tokens.border_subtle)
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg).border_color(hover_border))
        .child(label.into())
}

/// Semantic tinted action button (e.g., Approve/Deny, Grant/Revoke Input).
pub fn tinted_button(
    id: impl Into<ElementId>,
    label: impl Into<String>,
    accent: Rgba,
    tokens: &PaletteTokens,
) -> Stateful<Div> {
    let hover_bg = tokens.tint(accent, 0.20);
    let hover_border = tokens.tint(accent, 0.48);
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.0))
        .h(px(28.0))
        .px(px(10.5))
        .rounded(px(6.0))
        .bg(tokens.tint(accent, 0.12))
        .border_1()
        .border_color(tokens.tint(accent, 0.34))
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(accent)
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg).border_color(hover_border))
        .child(label.into())
}

/// Clean 26x26 square icon button with subtle hover wash and a crisp 14px SVG icon.
pub fn icon_button(
    id: impl Into<ElementId>,
    icon_name: &'static str,
    color: Rgba,
    tokens: &PaletteTokens,
) -> Stateful<Div> {
    let hover_bg = tokens.hover_wash();
    let hover_border = tokens.border_subtle;
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .w(px(26.0))
        .h(px(26.0))
        .flex_shrink_0()
        .rounded(px(6.0))
        .border_1()
        .border_color(tokens.tint(tokens.border_subtle, 0.0))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg).border_color(hover_border))
        .child(icon(icon_name, 14.0, color))
}
