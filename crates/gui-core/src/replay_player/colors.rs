//! ANSI color resolution for `ReplayPlayer` snapshots using `ThemePalette`.

use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor};

use crate::theme::{RgbaColor, ThemePalette};

pub(super) fn resolve_color(
    color: Color,
    colors: &Colors,
    palette: &ThemePalette,
    is_fg: bool,
) -> RgbaColor {
    match color {
        Color::Spec(rgb) => RgbaColor {
            r: rgb.r,
            g: rgb.g,
            b: rgb.b,
            a: 255,
        },
        Color::Indexed(idx) => {
            if let Some(rgb) = colors[idx as usize] {
                RgbaColor {
                    r: rgb.r,
                    g: rgb.g,
                    b: rgb.b,
                    a: 255,
                }
            } else {
                xterm_256_color(idx, palette)
            }
        }
        Color::Named(named) => {
            if let Some(rgb) = colors[named] {
                return RgbaColor {
                    r: rgb.r,
                    g: rgb.g,
                    b: rgb.b,
                    a: 255,
                };
            }
            match named {
                NamedColor::Foreground | NamedColor::BrightForeground => palette.text_primary,
                NamedColor::Background => palette.bg_base,
                NamedColor::Cursor => palette.cta_bg,
                NamedColor::Black | NamedColor::DimBlack => palette.bg_elevated,
                NamedColor::BrightBlack => palette.text_muted,
                NamedColor::Red | NamedColor::BrightRed | NamedColor::DimRed => palette.status_err,
                NamedColor::Green | NamedColor::BrightGreen | NamedColor::DimGreen => {
                    palette.status_ok
                }
                NamedColor::Yellow | NamedColor::BrightYellow | NamedColor::DimYellow => {
                    palette.status_warn
                }
                NamedColor::Blue
                | NamedColor::BrightBlue
                | NamedColor::DimBlue
                | NamedColor::Magenta
                | NamedColor::BrightMagenta
                | NamedColor::DimMagenta => palette.accent_steel,
                NamedColor::Cyan | NamedColor::BrightCyan | NamedColor::DimCyan => {
                    palette.accent_sage
                }
                NamedColor::White | NamedColor::BrightWhite | NamedColor::DimWhite => {
                    if is_fg {
                        palette.text_primary
                    } else {
                        palette.text_secondary
                    }
                }
                _ => {
                    if is_fg {
                        palette.text_secondary
                    } else {
                        palette.bg_base
                    }
                }
            }
        }
    }
}

fn xterm_256_color(idx: u8, palette: &ThemePalette) -> RgbaColor {
    match idx {
        0 => palette.bg_elevated,
        1 | 9 => palette.status_err,
        2 | 10 => palette.status_ok,
        3 | 11 => palette.status_warn,
        4 | 5 | 12 | 13 => palette.accent_steel,
        6 | 14 => palette.accent_sage,
        7 => palette.text_secondary,
        8 => palette.text_muted,
        15 => palette.text_primary,
        16..=231 => {
            let v = idx - 16;
            let level = |n: u8| if n == 0 { 0 } else { 55 + n * 40 };
            RgbaColor {
                r: level(v / 36),
                g: level((v % 36) / 6),
                b: level(v % 6),
                a: 255,
            }
        }
        232..=255 => {
            let gray = 8 + (idx - 232) * 10;
            RgbaColor {
                r: gray,
                g: gray,
                b: gray,
                a: 255,
            }
        }
    }
}
