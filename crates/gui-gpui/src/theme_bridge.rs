//! Bridge between framework-agnostic `bssh_gui_core::theme` types and `gpui`.
//!
//! Visual invariants ("Quiet Desaturated Architectural Luxury"):
//! - 92% dark sculpted neutrals (`#090B0F`, `#11151C`, `#161C26`, `#222833`)
//! - Crisp Alabaster Monochrome primary CTAs (`#E8ECF1` bg + `#0B0D11` text)
//! - Muted Mineral Sage-Teal (`#67A89E`), Forest Sage (`#61A082`), Steel (`#7C9BB8`),
//!   Warm Sand-Ochre (`#C2995E`), Clay-Rose (`#C47070`). Zero violet/pink.

use std::cell::Cell;

use bssh_gui_core::theme::{RgbaColor, ThemeId, ThemePalette};
use gpui::{BoxShadow, Hsla, Rgba, SharedString, Styled, Svg, point, px, svg};

thread_local! {
    static ACTIVE_THEME_IS_LIGHT: Cell<bool> = const { Cell::new(false) };
}

/// Default UI sans font family (matches bundled `NotoSans-*.ttf`).
pub const FONT_UI: &str = "Noto Sans";

/// Default GPU terminal monospace font family (matches bundled `JetBrainsMono-*.ttf`).
pub const FONT_MONO: &str = "JetBrains Mono";

/// Returns the platform-appropriate keyboard shortcut label (macOS vs Linux/Windows).
#[inline]
pub const fn platform_shortcut(macos: &'static str, non_macos: &'static str) -> &'static str {
    #[cfg(target_os = "macos")]
    {
        let _ = non_macos;
        macos
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = macos;
        non_macos
    }
}

/// Resolves bundled icon names to static asset paths without heap allocation.
#[inline]
pub fn icon_asset_path(name: &'static str) -> SharedString {
    match name {
        "terminal" => SharedString::new_static("icons/terminal.svg"),
        "network" => SharedString::new_static("icons/network.svg"),
        "server" => SharedString::new_static("icons/server.svg"),
        "folder" => SharedString::new_static("icons/folder.svg"),
        "folder-open" => SharedString::new_static("icons/folder-open.svg"),
        "file" => SharedString::new_static("icons/file.svg"),
        "shield" => SharedString::new_static("icons/shield.svg"),
        "cpu" => SharedString::new_static("icons/cpu.svg"),
        "play" => SharedString::new_static("icons/play.svg"),
        "settings" => SharedString::new_static("icons/settings.svg"),
        "search" => SharedString::new_static("icons/search.svg"),
        "plus" => SharedString::new_static("icons/plus.svg"),
        "x" => SharedString::new_static("icons/x.svg"),
        "columns" => SharedString::new_static("icons/columns.svg"),
        "radio" => SharedString::new_static("icons/radio.svg"),
        "users" => SharedString::new_static("icons/users.svg"),
        "copy" => SharedString::new_static("icons/copy.svg"),
        "check" => SharedString::new_static("icons/check.svg"),
        "lock" => SharedString::new_static("icons/lock.svg"),
        "unlock" => SharedString::new_static("icons/unlock.svg"),
        "refresh" => SharedString::new_static("icons/refresh.svg"),
        "trash" => SharedString::new_static("icons/trash.svg"),
        "edit" => SharedString::new_static("icons/edit.svg"),
        "upload" => SharedString::new_static("icons/upload.svg"),
        "download" => SharedString::new_static("icons/download.svg"),
        "chevron-right" => SharedString::new_static("icons/chevron-right.svg"),
        "chevron-left" => SharedString::new_static("icons/chevron-left.svg"),
        "chevron-up" => SharedString::new_static("icons/chevron-up.svg"),
        "chevron-down" => SharedString::new_static("icons/chevron-down.svg"),
        "key" => SharedString::new_static("icons/key.svg"),
        "globe" => SharedString::new_static("icons/globe.svg"),
        "sidebar" => SharedString::new_static("icons/sidebar.svg"),
        "alert" => SharedString::new_static("icons/alert.svg"),
        "sliders" => SharedString::new_static("icons/sliders.svg"),
        "zap" => SharedString::new_static("icons/zap.svg"),
        "arrow-up" => SharedString::new_static("icons/arrow-up.svg"),
        "external-link" => SharedString::new_static("icons/external-link.svg"),
        "dock-in" => SharedString::new_static("icons/dock-in.svg"),
        "clock" => SharedString::new_static("icons/clock.svg"),
        other => SharedString::from(format!("icons/{other}.svg")),
    }
}

/// Renders an embedded 24x24 Lucide-style stroke SVG icon tinted to `color`.
#[inline]
pub fn icon(name: &'static str, size_px: f32, color: Rgba) -> Svg {
    svg()
        .path(icon_asset_path(name))
        .size(px(size_px))
        .text_color(color)
        .flex_shrink_0()
}

/// Converts a core `RgbaColor` into a `gpui::Rgba`.
#[inline]
pub fn to_gpui(c: RgbaColor) -> Rgba {
    let (r, g, b, a) = c.as_f32_rgba();
    Rgba { r, g, b, a }
}

/// Converts a core `RgbaColor` into a `gpui::Hsla`.
#[inline]
pub fn to_hsla(c: RgbaColor) -> Hsla {
    to_gpui(c).into()
}

/// Returns a copy of a `gpui::Rgba` with an overridden alpha in `0.0..=1.0`.
#[inline]
pub fn with_alpha(c: Rgba, alpha: f32) -> Rgba {
    c.alpha(alpha)
}

/// Constructs a `gpui::Rgba` from a packed `0xRRGGBB` literal and alpha in `0.0..=1.0`.
#[inline]
pub fn hex_alpha(hex: u32, alpha: f32) -> Rgba {
    let r = ((hex >> 16) & 0xff) as f32 / 255.0;
    let g = ((hex >> 8) & 0xff) as f32 / 255.0;
    let b = (hex & 0xff) as f32 / 255.0;
    Rgba {
        r,
        g,
        b,
        a: alpha.clamp(0.0, 1.0),
    }
}

/// Pre-converted GPU palette tokens derived from a `ThemePalette`.
#[derive(Clone, Copy, Debug)]
pub struct PaletteTokens {
    pub bg_base: Rgba,
    pub bg_surface: Rgba,
    pub bg_elevated: Rgba,
    pub bg_glass: Rgba,
    pub border_subtle: Rgba,
    pub border_strong: Rgba,
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub text_muted: Rgba,
    pub cta_bg: Rgba,
    pub cta_fg: Rgba,
    pub accent_sage: Rgba,
    pub accent_steel: Rgba,
    pub status_ok: Rgba,
    pub status_warn: Rgba,
    pub status_err: Rgba,
    pub ai_amber: Rgba,
    pub aurora_tint: Rgba,
    pub aurora_opacity: f32,
}

impl PaletteTokens {
    /// Builds GPU-ready color tokens from a `bssh_gui_core::theme::ThemePalette`.
    pub fn from_palette(p: ThemePalette) -> Self {
        let tokens = Self {
            bg_base: to_gpui(p.bg_base),
            bg_surface: to_gpui(p.bg_surface),
            bg_elevated: to_gpui(p.bg_elevated),
            bg_glass: to_gpui(p.bg_glass),
            border_subtle: to_gpui(p.border_subtle),
            border_strong: to_gpui(p.border_strong),
            text_primary: to_gpui(p.text_primary),
            text_secondary: to_gpui(p.text_secondary),
            text_muted: to_gpui(p.text_muted),
            cta_bg: to_gpui(p.cta_bg),
            cta_fg: to_gpui(p.cta_fg),
            accent_sage: to_gpui(p.accent_sage),
            accent_steel: to_gpui(p.accent_steel),
            status_ok: to_gpui(p.status_ok),
            status_warn: to_gpui(p.status_warn),
            status_err: to_gpui(p.status_err),
            ai_amber: to_gpui(p.ai_amber),
            aurora_tint: to_gpui(p.aurora_tint),
            aurora_opacity: p.aurora_opacity,
        };
        ACTIVE_THEME_IS_LIGHT.with(|flag| flag.set(tokens.is_light()));
        tokens
    }

    /// Subtle translucent hover background matching the active surface family.
    #[inline]
    pub fn hover_wash(&self) -> Rgba {
        with_alpha(self.text_primary, 0.06)
    }

    /// Subtle specular rim highlight for floating islands and glass cards.
    #[inline]
    pub fn specular_rim(&self) -> Rgba {
        with_alpha(self.text_primary, 0.09)
    }

    /// Translucent overlay scrim used behind Spotlight, Tunnels, Snippets, and Pair Ops.
    #[inline]
    pub fn scrim(&self) -> Rgba {
        if self.is_light() {
            hex_alpha(0x0F172A, 0.38)
        } else {
            hex_alpha(0x05070A, 0.62)
        }
    }

    /// Soft tinted fill for semantic badges (sage, ok, warn, err, amber, steel).
    #[inline]
    pub fn tint(&self, color: Rgba, alpha: f32) -> Rgba {
        with_alpha(color, alpha)
    }

    /// Terminal canvas fill slightly recessed beneath elevated glass chrome.
    #[inline]
    pub fn terminal_bg(&self) -> Rgba {
        with_alpha(self.bg_base, 0.88)
    }

    /// Returns `true` when the active theme is a light surface palette (e.g. Atelier Porcelain).
    #[inline]
    pub fn is_light(&self) -> bool {
        self.bg_base.r > 0.5
    }

    /// Translucent background for floating top-bar spatial islands.
    #[inline]
    pub fn island_bg(&self) -> Rgba {
        if self.is_light() {
            with_alpha(self.bg_surface, 0.90)
        } else {
            with_alpha(self.bg_surface, 0.82)
        }
    }

    /// Hairline rim border for floating top-bar spatial islands.
    #[inline]
    pub fn island_border(&self) -> Rgba {
        if self.is_light() {
            hex_alpha(0x0F172A, 0.12)
        } else {
            hex_alpha(0xFFFFFF, 0.11)
        }
    }

    /// Translucent background for the bottom adaptive spatial dock.
    #[inline]
    pub fn dock_bg(&self) -> Rgba {
        if self.is_light() {
            with_alpha(self.bg_surface, 0.94)
        } else {
            with_alpha(self.bg_surface, 0.90)
        }
    }

    /// Specular rim border for the bottom adaptive spatial dock.
    #[inline]
    pub fn dock_border(&self) -> Rgba {
        if self.is_light() {
            hex_alpha(0x0F172A, 0.14)
        } else {
            hex_alpha(0xFFFFFF, 0.15)
        }
    }

    /// Translucent glass fill for Spatial Canvas cards.
    #[inline]
    pub fn card_bg(&self) -> Rgba {
        if self.is_light() {
            with_alpha(self.bg_surface, 0.92)
        } else {
            with_alpha(self.bg_surface, 0.80)
        }
    }

    /// Subtle hairline border for Spatial Canvas cards.
    #[inline]
    pub fn card_border(&self) -> Rgba {
        if self.is_light() {
            hex_alpha(0x0F172A, 0.10)
        } else {
            hex_alpha(0xFFFFFF, 0.10)
        }
    }

    /// Deep recessed card fill hosting live GPU terminal surfaces.
    #[inline]
    pub fn terminal_card_bg(&self) -> Rgba {
        if self.is_light() {
            self.bg_base
        } else {
            hex_alpha(0x080A0E, 0.96)
        }
    }

    /// Active mode pill fill inside the adaptive spatial dock.
    #[inline]
    pub fn dock_active_bg(&self) -> Rgba {
        if self.is_light() {
            hex_alpha(0x0F172A, 0.08)
        } else {
            hex_alpha(0x1B232E, 0.95)
        }
    }
}

/// Elevation shadow for sculpted floating top islands and the adaptive dock.
pub fn shadow_island() -> Vec<BoxShadow> {
    let is_light = ACTIVE_THEME_IS_LIGHT.with(Cell::get);
    if is_light {
        vec![
            BoxShadow {
                color: hex_alpha(0x0F172A, 0.16).into(),
                offset: point(px(0.0), px(10.0)),
                blur_radius: px(28.0),
                spread_radius: px(-8.0),
                inset: false,
            },
            BoxShadow {
                color: hex_alpha(0xFFFFFF, 0.60).into(),
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: true,
            },
        ]
    } else {
        vec![
            BoxShadow {
                color: hex_alpha(0x000000, 0.42).into(),
                offset: point(px(0.0), px(12.0)),
                blur_radius: px(32.0),
                spread_radius: px(-8.0),
                inset: false,
            },
            BoxShadow {
                color: hex_alpha(0xFFFFFF, 0.05).into(),
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: true,
            },
        ]
    }
}

/// Elevation shadow for cards seated on the Spatial Canvas.
pub fn shadow_card() -> Vec<BoxShadow> {
    shadow_card_for_light(ACTIVE_THEME_IS_LIGHT.with(Cell::get))
}

/// Elevation shadow for cards with explicit light/dark surface selection.
pub fn shadow_card_for_light(is_light: bool) -> Vec<BoxShadow> {
    if is_light {
        vec![BoxShadow {
            color: hex_alpha(0x0F172A, 0.14).into(),
            offset: point(px(0.0), px(4.0)),
            blur_radius: px(16.0),
            spread_radius: px(-6.0),
            inset: false,
        }]
    } else {
        vec![BoxShadow {
            color: hex_alpha(0x000000, 0.28).into(),
            offset: point(px(0.0), px(6.0)),
            blur_radius: px(18.0),
            spread_radius: px(-6.0),
            inset: false,
        }]
    }
}

/// Display metadata and swatch preview colors for the 5 curated architectural themes.
#[derive(Clone, Copy, Debug)]
pub struct ThemeChoice {
    pub id: ThemeId,
    pub label: &'static str,
    pub description: &'static str,
    pub swatches: [u32; 4],
}

/// Ordered catalog of the 5 quiet-luxury themes shown in Settings (Penpot 06.C).
pub const THEME_CHOICES: [ThemeChoice; 5] = [
    ThemeChoice {
        id: ThemeId::AetherNight,
        label: "Aether Night",
        description: "Obsidian slate, mineral sage-teal, crisp alabaster CTAs.",
        swatches: [0x090B0F, 0x161C26, 0x67A89E, 0xE8ECF1],
    },
    ThemeChoice {
        id: ThemeId::TactileCarbon,
        label: "Tactile Carbon",
        description: "Matte graphite decks with restrained steel telemetry.",
        swatches: [0x0D0F12, 0x1B1F26, 0x7C9BB8, 0xDCE1E8],
    },
    ThemeChoice {
        id: ThemeId::AtelierPorcelain,
        label: "Atelier Porcelain",
        description: "Warm architectural paper light mode with ink contrast.",
        swatches: [0xF2F3F5, 0xE3E6EC, 0x4E857C, 0x12161E],
    },
    ThemeChoice {
        id: ThemeId::ObsidianMono,
        label: "Obsidian Mono",
        description: "Pure monochrome charcoal with hairline specular rims.",
        swatches: [0x07080A, 0x14171D, 0x9AA3AF, 0xF0F2F5],
    },
    ThemeChoice {
        id: ThemeId::NordicBrass,
        label: "Nordic Brass",
        description: "Deep fjord basalt tempered with warm sand-ochre.",
        swatches: [0x0C0F12, 0x191F24, 0xC2995E, 0xEAE6DE],
    },
];

/// Returns the human-readable label for a `ThemeId`.
pub fn theme_label(id: ThemeId) -> &'static str {
    THEME_CHOICES
        .iter()
        .find(|choice| choice.id == id)
        .map(|choice| choice.label)
        .unwrap_or("Aether Night")
}

/// Post-Quantum Cryptography enforcement policy exposed in Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PqcPolicy {
    Prefer,
    Require,
    WarnClassical,
}

impl PqcPolicy {
    pub const ALL: [PqcPolicy; 3] = [Self::Prefer, Self::Require, Self::WarnClassical];

    pub fn label(self) -> &'static str {
        match self {
            Self::Prefer => "Prefer",
            Self::Require => "Require",
            Self::WarnClassical => "WarnClassical",
        }
    }

    pub fn summary(self) -> &'static str {
        match self {
            Self::Prefer => "Negotiate ML-KEM-768 + X25519 when offered; allow fallback silently.",
            Self::Require => "Refuse classical-only SSH handshakes; fail closed without PQC.",
            Self::WarnClassical => "Connect to legacy hosts but surface an ochre CL warning pill.",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_eq(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn spatial_surface_tokens_distinguish_dark_and_light_palettes() {
        let dark = PaletteTokens::from_palette(ThemeId::AetherNight.palette());
        assert!(!dark.is_light());
        assert!(approx_eq(dark.island_bg().a, 0.82));
        assert!(approx_eq(dark.island_border().a, 0.11));
        assert!(approx_eq(dark.dock_bg().a, 0.90));
        assert!(approx_eq(dark.dock_border().a, 0.15));
        assert!(approx_eq(dark.card_bg().a, 0.80));
        assert!(approx_eq(dark.card_border().a, 0.10));
        assert!(approx_eq(dark.terminal_card_bg().a, 0.96));
        assert!(approx_eq(dark.dock_active_bg().a, 0.95));

        let light = PaletteTokens::from_palette(ThemeId::AtelierPorcelain.palette());
        assert!(light.is_light());
        assert!(approx_eq(light.island_bg().a, 0.90));
        assert!(approx_eq(light.island_border().a, 0.12));
        assert!(approx_eq(light.dock_bg().a, 0.94));
        assert!(approx_eq(light.dock_border().a, 0.14));
        assert!(approx_eq(light.card_bg().a, 0.92));
        assert!(approx_eq(light.card_border().a, 0.10));
        assert!(approx_eq(light.terminal_card_bg().r, light.bg_base.r));
        assert!(approx_eq(light.dock_active_bg().a, 0.08));
    }
}
