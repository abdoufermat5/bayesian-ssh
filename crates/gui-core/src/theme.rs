use serde::{Deserialize, Serialize};

/// Five quiet, desaturated themes inspired by the Penpot design system.
/// Zero neon violet/pink accents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ThemeId {
    #[default]
    AetherNight,
    TactileCarbon,
    AtelierPorcelain,
    ObsidianMono,
    NordicBrass,
}

impl ThemeId {
    pub fn all() -> &'static [ThemeId] {
        &[
            Self::AetherNight,
            Self::TactileCarbon,
            Self::AtelierPorcelain,
            Self::ObsidianMono,
            Self::NordicBrass,
        ]
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::AetherNight => "Aether Night",
            Self::TactileCarbon => "Tactile Carbon",
            Self::AtelierPorcelain => "Atelier Porcelain",
            Self::ObsidianMono => "Obsidian Mono",
            Self::NordicBrass => "Nordic Brass",
        }
    }

    pub fn is_light(&self) -> bool {
        matches!(self, Self::AtelierPorcelain)
    }

    pub fn palette(&self) -> ThemePalette {
        match self {
            Self::AetherNight => ThemePalette {
                bg_base: RgbaColor::from_hex(0x090B0F, 255),
                bg_surface: RgbaColor::from_hex(0x11151C, 255),
                bg_elevated: RgbaColor::from_hex(0x161C26, 255),
                bg_glass: RgbaColor::from_hex(0x141922, 230),
                border_subtle: RgbaColor::from_hex(0x222833, 255),
                border_strong: RgbaColor::from_hex(0x323B4A, 255),
                text_primary: RgbaColor::from_hex(0xECEFF4, 255),
                text_secondary: RgbaColor::from_hex(0xA6B0BF, 255),
                text_muted: RgbaColor::from_hex(0x7D8898, 255),
                cta_bg: RgbaColor::from_hex(0xE8ECF1, 255),
                cta_fg: RgbaColor::from_hex(0x0B0D11, 255),
                accent_sage: RgbaColor::from_hex(0x67A89E, 255),
                accent_steel: RgbaColor::from_hex(0x7C9BB8, 255),
                status_ok: RgbaColor::from_hex(0x61A082, 255),
                status_warn: RgbaColor::from_hex(0xC2995E, 255),
                status_err: RgbaColor::from_hex(0xC47070, 255),
                ai_amber: RgbaColor::from_hex(0xC2995E, 255),
                aurora_tint: RgbaColor::from_hex(0x67A89E, 255),
                aurora_opacity: 0.05,
            },
            Self::TactileCarbon => ThemePalette {
                bg_base: RgbaColor::from_hex(0x0C0D10, 255),
                bg_surface: RgbaColor::from_hex(0x15171C, 255),
                bg_elevated: RgbaColor::from_hex(0x1D2027, 255),
                bg_glass: RgbaColor::from_hex(0x17191F, 235),
                border_subtle: RgbaColor::from_hex(0x282B33, 255),
                border_strong: RgbaColor::from_hex(0x3B3F4A, 255),
                text_primary: RgbaColor::from_hex(0xECEEF2, 255),
                text_secondary: RgbaColor::from_hex(0xA7AFBC, 255),
                text_muted: RgbaColor::from_hex(0x8790A0, 255),
                cta_bg: RgbaColor::from_hex(0xE5E7EB, 255),
                cta_fg: RgbaColor::from_hex(0x0C0D10, 255),
                accent_sage: RgbaColor::from_hex(0x6BA396, 255),
                accent_steel: RgbaColor::from_hex(0x849AB0, 255),
                status_ok: RgbaColor::from_hex(0x679E85, 255),
                status_warn: RgbaColor::from_hex(0xC29A63, 255),
                status_err: RgbaColor::from_hex(0xC27272, 255),
                ai_amber: RgbaColor::from_hex(0xC29A63, 255),
                aurora_tint: RgbaColor::from_hex(0x6BA396, 255),
                aurora_opacity: 0.04,
            },
            Self::AtelierPorcelain => ThemePalette {
                bg_base: RgbaColor::from_hex(0xF4F5F7, 255),
                bg_surface: RgbaColor::from_hex(0xFFFFFF, 255),
                bg_elevated: RgbaColor::from_hex(0xECEFF3, 255),
                bg_glass: RgbaColor::from_hex(0xFFFFFF, 235),
                border_subtle: RgbaColor::from_hex(0xD9DFE7, 255),
                border_strong: RgbaColor::from_hex(0xB8C2CF, 255),
                text_primary: RgbaColor::from_hex(0x14181F, 255),
                text_secondary: RgbaColor::from_hex(0x434E5E, 255),
                text_muted: RgbaColor::from_hex(0x5C6777, 255),
                cta_bg: RgbaColor::from_hex(0x14181F, 255),
                cta_fg: RgbaColor::from_hex(0xF8FAFC, 255),
                accent_sage: RgbaColor::from_hex(0x2B6E65, 255),
                accent_steel: RgbaColor::from_hex(0x3B5F82, 255),
                status_ok: RgbaColor::from_hex(0x26694D, 255),
                status_warn: RgbaColor::from_hex(0x8A6220, 255),
                status_err: RgbaColor::from_hex(0x9E3B3B, 255),
                ai_amber: RgbaColor::from_hex(0x8A6220, 255),
                aurora_tint: RgbaColor::from_hex(0x2B6E65, 255),
                aurora_opacity: 0.04,
            },
            Self::ObsidianMono => ThemePalette {
                bg_base: RgbaColor::from_hex(0x000000, 255),
                bg_surface: RgbaColor::from_hex(0x0B0C0E, 255),
                bg_elevated: RgbaColor::from_hex(0x14161A, 255),
                bg_glass: RgbaColor::from_hex(0x0D0E12, 232),
                border_subtle: RgbaColor::from_hex(0x1E2229, 255),
                border_strong: RgbaColor::from_hex(0x303640, 255),
                text_primary: RgbaColor::from_hex(0xF2F4F8, 255),
                text_secondary: RgbaColor::from_hex(0xA8B1BE, 255),
                text_muted: RgbaColor::from_hex(0x7E8794, 255),
                cta_bg: RgbaColor::from_hex(0xF2F4F8, 255),
                cta_fg: RgbaColor::from_hex(0x050608, 255),
                accent_sage: RgbaColor::from_hex(0x7EA39D, 255),
                accent_steel: RgbaColor::from_hex(0x8EA3B8, 255),
                status_ok: RgbaColor::from_hex(0x6FA38A, 255),
                status_warn: RgbaColor::from_hex(0xBFA06D, 255),
                status_err: RgbaColor::from_hex(0xC27878, 255),
                ai_amber: RgbaColor::from_hex(0xBFA06D, 255),
                aurora_tint: RgbaColor::from_hex(0x8EA3B8, 255),
                aurora_opacity: 0.03,
            },
            Self::NordicBrass => ThemePalette {
                bg_base: RgbaColor::from_hex(0x101215, 255),
                bg_surface: RgbaColor::from_hex(0x181B20, 255),
                bg_elevated: RgbaColor::from_hex(0x20242B, 255),
                bg_glass: RgbaColor::from_hex(0x181B20, 232),
                border_subtle: RgbaColor::from_hex(0x2B3038, 255),
                border_strong: RgbaColor::from_hex(0x3D434E, 255),
                text_primary: RgbaColor::from_hex(0xEEEBE4, 255),
                text_secondary: RgbaColor::from_hex(0xACA9A0, 255),
                text_muted: RgbaColor::from_hex(0x94928B, 255),
                cta_bg: RgbaColor::from_hex(0xBFA06A, 255),
                cta_fg: RgbaColor::from_hex(0x111316, 255),
                accent_sage: RgbaColor::from_hex(0x6D9C94, 255),
                accent_steel: RgbaColor::from_hex(0x7F94A8, 255),
                status_ok: RgbaColor::from_hex(0x689C83, 255),
                status_warn: RgbaColor::from_hex(0xBFA06A, 255),
                status_err: RgbaColor::from_hex(0xC87D7D, 255),
                ai_amber: RgbaColor::from_hex(0xBFA06A, 255),
                aurora_tint: RgbaColor::from_hex(0xBFA06A, 255),
                aurora_opacity: 0.04,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RgbaColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl RgbaColor {
    pub const fn from_hex(hex: u32, a: u8) -> Self {
        Self {
            r: ((hex >> 16) & 0xFF) as u8,
            g: ((hex >> 8) & 0xFF) as u8,
            b: (hex & 0xFF) as u8,
            a,
        }
    }

    pub const fn to_u32_rgb(&self) -> u32 {
        ((self.r as u32) << 16) | ((self.g as u32) << 8) | (self.b as u32)
    }

    pub fn as_f32_rgba(&self) -> (f32, f32, f32, f32) {
        (
            self.r as f32 / 255.0,
            self.g as f32 / 255.0,
            self.b as f32 / 255.0,
            self.a as f32 / 255.0,
        )
    }

    /// WCAG 2.2 relative luminance using exact sRGB linearization.
    pub fn relative_luminance(&self) -> f64 {
        fn linearize(channel: u8) -> f64 {
            let s = channel as f64 / 255.0;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        }

        0.2126 * linearize(self.r) + 0.7152 * linearize(self.g) + 0.0722 * linearize(self.b)
    }

    /// WCAG 2.2 contrast ratio in `[1.0, 21.0]`.
    pub fn contrast_ratio(&self, other: &Self) -> f64 {
        let l1 = self.relative_luminance();
        let l2 = other.relative_luminance();
        let (lighter, darker) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (lighter + 0.05) / (darker + 0.05)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ThemePalette {
    pub bg_base: RgbaColor,
    pub bg_surface: RgbaColor,
    pub bg_elevated: RgbaColor,
    pub bg_glass: RgbaColor,
    pub border_subtle: RgbaColor,
    pub border_strong: RgbaColor,
    pub text_primary: RgbaColor,
    pub text_secondary: RgbaColor,
    pub text_muted: RgbaColor,
    pub cta_bg: RgbaColor,
    pub cta_fg: RgbaColor,
    pub accent_sage: RgbaColor,
    pub accent_steel: RgbaColor,
    pub status_ok: RgbaColor,
    pub status_warn: RgbaColor,
    pub status_err: RgbaColor,
    pub ai_amber: RgbaColor,
    pub aurora_tint: RgbaColor,
    pub aurora_opacity: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GpuEffectsConfig {
    pub window_blur: bool,
    pub aurora_opacity: f32,
    pub reduced_motion: bool,
    pub font_size_px: f32,
    pub line_height: f32,
}

impl Default for GpuEffectsConfig {
    fn default() -> Self {
        Self {
            window_blur: false,
            aurora_opacity: 0.0,
            reduced_motion: false,
            font_size_px: 13.0,
            line_height: 1.4,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_themes_meet_wcag_aa_contrast() {
        for theme in ThemeId::all() {
            let p = theme.palette();
            let surfaces = [
                ("bg_base", p.bg_base),
                ("bg_surface", p.bg_surface),
                ("bg_elevated", p.bg_elevated),
            ];
            let foregrounds = [
                ("text_primary", p.text_primary),
                ("text_secondary", p.text_secondary),
                ("text_muted", p.text_muted),
                ("status_ok", p.status_ok),
                ("status_warn", p.status_warn),
                ("status_err", p.status_err),
            ];
            for (fg_name, fg) in foregrounds {
                for (bg_name, bg) in surfaces {
                    let ratio = fg.contrast_ratio(&bg);
                    assert!(
                        ratio >= 4.5,
                        "{theme:?} {fg_name}/{bg_name} contrast ratio {ratio:.2} < 4.5 (WCAG 2.2 AA)"
                    );
                }
            }

            let cta_ratio = p.cta_fg.contrast_ratio(&p.cta_bg);
            assert!(
                cta_ratio >= 4.5,
                "{theme:?} cta_fg/cta_bg contrast ratio {cta_ratio:.2} < 4.5"
            );
        }
    }

    #[test]
    fn hex_roundtrip_and_light_flag() {
        let c = RgbaColor::from_hex(0x67A89E, 230);
        assert_eq!(c.to_u32_rgb(), 0x67A89E);
        assert_eq!(c.a, 230);
        assert!(ThemeId::AtelierPorcelain.is_light());
        assert!(!ThemeId::AetherNight.is_light());
        assert_eq!(ThemeId::all().len(), 5);
    }
}
