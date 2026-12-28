use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};

use crate::terminal::{TerminalCursorShape, TerminalModeFlags};
use crate::theme::{RgbaColor, ThemePalette};

pub(super) fn mode_flags_from_term_mode(mode: TermMode) -> TerminalModeFlags {
    TerminalModeFlags {
        bracketed_paste: mode.contains(TermMode::BRACKETED_PASTE),
        app_cursor: mode.contains(TermMode::APP_CURSOR),
        mouse_mode: mode.intersects(TermMode::MOUSE_MODE),
        sgr_mouse: mode.contains(TermMode::SGR_MOUSE),
        alt_screen: mode.contains(TermMode::ALT_SCREEN),
        show_cursor: mode.contains(TermMode::SHOW_CURSOR),
    }
}

pub(super) fn map_cursor_shape(shape: CursorShape) -> TerminalCursorShape {
    match shape {
        CursorShape::Block => TerminalCursorShape::Block,
        CursorShape::Beam => TerminalCursorShape::Beam,
        CursorShape::Underline => TerminalCursorShape::Underline,
        CursorShape::HollowBlock => TerminalCursorShape::HollowBlock,
        CursorShape::Hidden => TerminalCursorShape::Hidden,
    }
}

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
                NamedColor::Blue | NamedColor::BrightBlue | NamedColor::DimBlue => {
                    palette.accent_steel
                }
                NamedColor::Magenta | NamedColor::BrightMagenta | NamedColor::DimMagenta => {
                    palette.accent_steel
                }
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
        1 => palette.status_err,
        2 => palette.status_ok,
        3 => palette.status_warn,
        4 => palette.accent_steel,
        5 => palette.accent_steel,
        6 => palette.accent_sage,
        7 => palette.text_secondary,
        8 => palette.text_muted,
        9 => palette.status_err,
        10 => palette.status_ok,
        11 => palette.status_warn,
        12 => palette.accent_steel,
        13 => palette.accent_steel,
        14 => palette.accent_sage,
        15 => palette.text_primary,
        16..=231 => {
            let v = idx - 16;
            let r = v / 36;
            let g = (v % 36) / 6;
            let b = v % 6;
            let level = |n: u8| if n == 0 { 0 } else { 55 + n * 40 };
            RgbaColor {
                r: level(r),
                g: level(g),
                b: level(b),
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
