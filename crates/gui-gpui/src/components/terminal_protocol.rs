//! Terminal keyboard, mouse reporting, and input-dispatch protocol encoders.
//!
//! Pure functions converting GPUI input events into VT100/xterm escape sequences
//! and resolving configurable terminal interaction semantics (right-click actions,
//! Smart `Ctrl+C` / `Ctrl+V`).

use bssh_gui_core::settings_store::RightClickAction;
use gpui::{Keystroke, Modifiers, MouseButton};

/// Computes the xterm CSI modifier parameter (`1 + shift + 2*alt + 4*ctrl`).
///
/// Returns `None` when none of Shift, Alt, or Ctrl are held.
fn xterm_modifier_param(modifiers: Modifiers) -> Option<u8> {
    let bits = u8::from(modifiers.shift)
        | (u8::from(modifiers.alt) << 1)
        | (u8::from(modifiers.control) << 2);
    (bits != 0).then_some(1 + bits)
}

/// Encodes an SS3 / CSI cursor or F1–F4 key with optional xterm modifiers.
fn encode_ss3_or_csi_key(final_byte: char, use_ss3: bool, mod_param: Option<u8>) -> Vec<u8> {
    if let Some(m) = mod_param {
        format!("\x1b[1;{m}{final_byte}").into_bytes()
    } else if use_ss3 {
        format!("\x1bO{final_byte}").into_bytes()
    } else {
        format!("\x1b[{final_byte}").into_bytes()
    }
}

/// Encodes a CSI tilde sequence (`\x1b[{code}~` or `\x1b[{code};{mod}~`).
fn encode_csi_tilde_key(code: u8, mod_param: Option<u8>) -> Vec<u8> {
    if let Some(m) = mod_param {
        format!("\x1b[{code};{m}~").into_bytes()
    } else {
        format!("\x1b[{code}~").into_bytes()
    }
}

/// Translates a GPUI [`Keystroke`] into VT100/xterm bytes for the active terminal PTY.
///
/// Never captures `platform` (Cmd/Super) shortcuts, returning `None` so host shortcuts pass through.
/// When `app_cursor` is `true` (DECCKM / `APP_CURSOR` mode), unmodified cursor keys emit SS3
/// sequences (`\x1bOA`..`D`, `\x1bOH`, `\x1bOF`) instead of CSI sequences.
pub fn encode_keystroke(ks: &Keystroke, app_cursor: bool) -> Option<Vec<u8>> {
    if ks.modifiers.platform {
        return None;
    }

    let key = ks.key.as_str();
    let mod_param = xterm_modifier_param(ks.modifiers);

    match key {
        // F1–F4: SS3 unmodified (\x1bOP..\x1bOS), CSI 1;{mod}P..S modified.
        "f1" => return Some(encode_ss3_or_csi_key('P', true, mod_param)),
        "f2" => return Some(encode_ss3_or_csi_key('Q', true, mod_param)),
        "f3" => return Some(encode_ss3_or_csi_key('R', true, mod_param)),
        "f4" => return Some(encode_ss3_or_csi_key('S', true, mod_param)),
        // F5–F12: CSI {code}[;{mod}]~.
        "f5" => return Some(encode_csi_tilde_key(15, mod_param)),
        "f6" => return Some(encode_csi_tilde_key(17, mod_param)),
        "f7" => return Some(encode_csi_tilde_key(18, mod_param)),
        "f8" => return Some(encode_csi_tilde_key(19, mod_param)),
        "f9" => return Some(encode_csi_tilde_key(20, mod_param)),
        "f10" => return Some(encode_csi_tilde_key(21, mod_param)),
        "f11" => return Some(encode_csi_tilde_key(23, mod_param)),
        "f12" => return Some(encode_csi_tilde_key(24, mod_param)),
        // Cursor & navigation keys (respect APP_CURSOR when unmodified).
        "up" => return Some(encode_ss3_or_csi_key('A', app_cursor, mod_param)),
        "down" => return Some(encode_ss3_or_csi_key('B', app_cursor, mod_param)),
        "right" => return Some(encode_ss3_or_csi_key('C', app_cursor, mod_param)),
        "left" => return Some(encode_ss3_or_csi_key('D', app_cursor, mod_param)),
        "home" => return Some(encode_ss3_or_csi_key('H', app_cursor, mod_param)),
        "end" => return Some(encode_ss3_or_csi_key('F', app_cursor, mod_param)),
        // Editing & paging keys.
        "insert" => return Some(encode_csi_tilde_key(2, mod_param)),
        "delete" => return Some(encode_csi_tilde_key(3, mod_param)),
        "pageup" => return Some(encode_csi_tilde_key(5, mod_param)),
        "pagedown" => return Some(encode_csi_tilde_key(6, mod_param)),
        _ => {}
    }

    if ks.modifiers.control {
        if !ks.modifiers.alt && !ks.modifiers.shift {
            if key.len() == 1 {
                let b = key.as_bytes()[0].to_ascii_lowercase();
                if b.is_ascii_lowercase() {
                    return Some(vec![b - b'a' + 1]);
                }
            }
            return match key {
                "[" => Some(vec![0x1b]),
                "\\" => Some(vec![0x1c]),
                "]" => Some(vec![0x1d]),
                "^" => Some(vec![0x1e]),
                "_" => Some(vec![0x1f]),
                "space" | "@" => Some(vec![0x00]),
                _ => None,
            };
        }
        if !ks.modifiers.alt {
            return match key {
                "^" => Some(vec![0x1e]),
                "_" => Some(vec![0x1f]),
                "@" => Some(vec![0x00]),
                _ => None,
            };
        }
        return None;
    }

    match key {
        "enter" => Some(b"\r".to_vec()),
        "backspace" if ks.modifiers.alt => Some(vec![0x1b, 0x7f]),
        "backspace" => Some(vec![0x7f]),
        "tab" if ks.modifiers.shift => Some(b"\x1b[Z".to_vec()),
        "tab" => Some(b"\t".to_vec()),
        "escape" => Some(vec![0x1b]),
        "space" => Some(b" ".to_vec()),
        _ if ks.modifiers.alt => {
            let ch = ks.key_char.as_deref().unwrap_or(key);
            if ch.chars().count() == 1 && ch.chars().all(|c| !c.is_control()) {
                let mut out = Vec::with_capacity(1 + ch.len());
                out.push(0x1b);
                out.extend_from_slice(ch.as_bytes());
                Some(out)
            } else {
                None
            }
        }
        _ => {
            let ch = ks.key_char.as_deref()?;
            if !ch.is_empty() && ch.chars().all(|c| !c.is_control()) {
                Some(ch.as_bytes().to_vec())
            } else {
                None
            }
        }
    }
}

/// Kind of pointer or scroll interaction to encode for terminal mouse reporting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseReportKind {
    /// Mouse button pressed.
    Press,
    /// Mouse button released.
    Release,
    /// Pointer dragged while a button is held.
    Drag,
    /// Scroll wheel moved upward.
    WheelUp,
    /// Scroll wheel moved downward.
    WheelDown,
}

/// Maps a GPUI [`MouseButton`] to its xterm base button code (`0` = Left, `1` = Middle, `2` = Right).
fn mouse_button_code(button: MouseButton) -> Option<u8> {
    match button {
        MouseButton::Left => Some(0),
        MouseButton::Middle => Some(1),
        MouseButton::Right => Some(2),
        MouseButton::Navigate(_) => None,
    }
}

/// Encodes a terminal mouse event using either SGR (1006) or X10 (1000/1002) protocol.
///
/// `col` and `row` are 0-based cell coordinates and are converted to 1-based terminal coordinates.
pub fn encode_mouse_event(
    button: MouseButton,
    kind: MouseReportKind,
    col: usize,
    row: usize,
    modifiers: Modifiers,
    sgr: bool,
) -> Option<Vec<u8>> {
    let base: u8 = match kind {
        MouseReportKind::Press => mouse_button_code(button)?,
        MouseReportKind::Release => {
            let btn = mouse_button_code(button)?;
            if sgr { btn } else { 3 }
        }
        MouseReportKind::Drag => mouse_button_code(button)? + 32,
        MouseReportKind::WheelUp => 64,
        MouseReportKind::WheelDown => 65,
    };

    let mod_bits = (u8::from(modifiers.shift) << 2)
        | (u8::from(modifiers.alt) << 3)
        | (u8::from(modifiers.control) << 4);
    let cb = base | mod_bits;

    let cx = col.saturating_add(1);
    let cy = row.saturating_add(1);

    if sgr {
        let suffix = if kind == MouseReportKind::Release {
            'm'
        } else {
            'M'
        };
        Some(format!("\x1b[<{cb};{cx};{cy}{suffix}").into_bytes())
    } else {
        let cx_byte = 32 + u8::try_from(cx.min(223)).unwrap_or(223);
        let cy_byte = 32 + u8::try_from(cy.min(223)).unwrap_or(223);
        Some(vec![0x1b, b'[', b'M', 32 + cb, cx_byte, cy_byte])
    }
}

/// Resolved action for a right-click inside a terminal viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RightClickDecision {
    /// Open the terminal context menu.
    OpenMenu,
    /// Paste clipboard text into the terminal.
    Paste,
    /// Copy the active terminal selection to the clipboard.
    CopySelection,
}

/// Resolves a terminal right-click according to user settings, Shift override, and selection state.
///
/// Holding `Shift` always forces [`RightClickDecision::OpenMenu`].
pub fn resolve_right_click(
    action: RightClickAction,
    shift_held: bool,
    has_selection: bool,
) -> RightClickDecision {
    if shift_held {
        return RightClickDecision::OpenMenu;
    }

    match action {
        RightClickAction::ContextMenu => RightClickDecision::OpenMenu,
        RightClickAction::Paste => RightClickDecision::Paste,
        RightClickAction::SmartCopyOrPaste => {
            if has_selection {
                RightClickDecision::CopySelection
            } else {
                RightClickDecision::Paste
            }
        }
    }
}

/// Returns `true` when `Ctrl+C` should copy the active terminal selection instead of sending `SIGINT`.
pub fn should_smart_copy(smart_ctrl_c_v: bool, ks: &Keystroke, has_selection: bool) -> bool {
    smart_ctrl_c_v
        && has_selection
        && ks.modifiers.control
        && !ks.modifiers.shift
        && !ks.modifiers.alt
        && !ks.modifiers.platform
        && ks.key.eq_ignore_ascii_case("c")
}

/// Returns `true` when `Ctrl+V` should paste from the clipboard instead of sending `0x16`.
pub fn should_smart_paste(smart_ctrl_c_v: bool, ks: &Keystroke) -> bool {
    smart_ctrl_c_v
        && ks.modifiers.control
        && !ks.modifiers.shift
        && !ks.modifiers.alt
        && !ks.modifiers.platform
        && ks.key.eq_ignore_ascii_case("v")
}

#[cfg(test)]
mod tests {
    use gpui::NavigationDirection;

    use super::*;

    fn ks(key: &str, modifiers: Modifiers, key_char: Option<&str>) -> Keystroke {
        Keystroke {
            modifiers,
            key: key.to_owned(),
            key_char: key_char.map(str::to_owned),
        }
    }

    fn plain(key: &str) -> Keystroke {
        ks(key, Modifiers::default(), None)
    }

    fn mods(shift: bool, alt: bool, control: bool) -> Modifiers {
        Modifiers {
            shift,
            alt,
            control,
            ..Modifiers::default()
        }
    }

    #[test]
    fn function_keys_f1_through_f12_unmodified() {
        let cases: &[(&str, &[u8])] = &[
            ("f1", b"\x1bOP"),
            ("f2", b"\x1bOQ"),
            ("f3", b"\x1bOR"),
            ("f4", b"\x1bOS"),
            ("f5", b"\x1b[15~"),
            ("f6", b"\x1b[17~"),
            ("f7", b"\x1b[18~"),
            ("f8", b"\x1b[19~"),
            ("f9", b"\x1b[20~"),
            ("f10", b"\x1b[21~"),
            ("f11", b"\x1b[23~"),
            ("f12", b"\x1b[24~"),
        ];

        for &(name, expected) in cases {
            assert_eq!(
                encode_keystroke(&plain(name), false).as_deref(),
                Some(expected),
                "unmodified {name} (app_cursor=false)"
            );
            assert_eq!(
                encode_keystroke(&plain(name), true).as_deref(),
                Some(expected),
                "unmodified {name} (app_cursor=true)"
            );
        }
    }

    #[test]
    fn function_keys_with_modifiers() {
        // Shift = 2, Alt = 3, Ctrl = 5, Shift+Ctrl = 6, Shift+Alt+Ctrl = 8
        assert_eq!(
            encode_keystroke(&ks("f1", mods(true, false, false), None), false).as_deref(),
            Some(b"\x1b[1;2P".as_slice())
        );
        assert_eq!(
            encode_keystroke(&ks("f2", mods(false, true, false), None), false).as_deref(),
            Some(b"\x1b[1;3Q".as_slice())
        );
        assert_eq!(
            encode_keystroke(&ks("f3", mods(false, false, true), None), false).as_deref(),
            Some(b"\x1b[1;5R".as_slice())
        );
        assert_eq!(
            encode_keystroke(&ks("f4", mods(true, true, true), None), false).as_deref(),
            Some(b"\x1b[1;8S".as_slice())
        );
        assert_eq!(
            encode_keystroke(&ks("f5", mods(false, false, true), None), false).as_deref(),
            Some(b"\x1b[15;5~".as_slice())
        );
        assert_eq!(
            encode_keystroke(&ks("f12", mods(true, false, true), None), false).as_deref(),
            Some(b"\x1b[24;6~".as_slice())
        );
    }

    #[test]
    fn arrows_home_end_respect_app_cursor_when_unmodified() {
        let cases: &[(&str, &[u8], &[u8])] = &[
            ("up", b"\x1b[A", b"\x1bOA"),
            ("down", b"\x1b[B", b"\x1bOB"),
            ("right", b"\x1b[C", b"\x1bOC"),
            ("left", b"\x1b[D", b"\x1bOD"),
            ("home", b"\x1b[H", b"\x1bOH"),
            ("end", b"\x1b[F", b"\x1bOF"),
        ];

        for &(name, csi, ss3) in cases {
            assert_eq!(
                encode_keystroke(&plain(name), false).as_deref(),
                Some(csi),
                "{name} normal cursor"
            );
            assert_eq!(
                encode_keystroke(&plain(name), true).as_deref(),
                Some(ss3),
                "{name} app cursor"
            );
        }
    }

    #[test]
    fn modified_arrows_and_navigation_keys() {
        // Ctrl+Left / Ctrl+Right (word navigation) — always CSI even in APP_CURSOR mode.
        assert_eq!(
            encode_keystroke(&ks("left", mods(false, false, true), None), false).as_deref(),
            Some(b"\x1b[1;5D".as_slice())
        );
        assert_eq!(
            encode_keystroke(&ks("right", mods(false, false, true), None), true).as_deref(),
            Some(b"\x1b[1;5C".as_slice())
        );
        // Alt+Left / Alt+Right
        assert_eq!(
            encode_keystroke(&ks("left", mods(false, true, false), None), false).as_deref(),
            Some(b"\x1b[1;3D".as_slice())
        );
        assert_eq!(
            encode_keystroke(&ks("right", mods(false, true, false), None), true).as_deref(),
            Some(b"\x1b[1;3C".as_slice())
        );
        // Shift+Up, Ctrl+Shift+End
        assert_eq!(
            encode_keystroke(&ks("up", mods(true, false, false), None), true).as_deref(),
            Some(b"\x1b[1;2A".as_slice())
        );
        assert_eq!(
            encode_keystroke(&ks("end", mods(true, false, true), None), true).as_deref(),
            Some(b"\x1b[1;6F".as_slice())
        );
        // Paging / editing keys unmodified & modified
        assert_eq!(
            encode_keystroke(&plain("insert"), false).as_deref(),
            Some(b"\x1b[2~".as_slice())
        );
        assert_eq!(
            encode_keystroke(&plain("delete"), false).as_deref(),
            Some(b"\x1b[3~".as_slice())
        );
        assert_eq!(
            encode_keystroke(&plain("pageup"), false).as_deref(),
            Some(b"\x1b[5~".as_slice())
        );
        assert_eq!(
            encode_keystroke(&plain("pagedown"), false).as_deref(),
            Some(b"\x1b[6~".as_slice())
        );
        assert_eq!(
            encode_keystroke(&ks("delete", mods(false, false, true), None), false).as_deref(),
            Some(b"\x1b[3;5~".as_slice())
        );
        assert_eq!(
            encode_keystroke(&ks("pageup", mods(true, false, false), None), false).as_deref(),
            Some(b"\x1b[5;2~".as_slice())
        );
    }

    #[test]
    fn basic_editing_ctrl_alt_and_platform_keys() {
        assert_eq!(
            encode_keystroke(&plain("enter"), false).as_deref(),
            Some(b"\r".as_slice())
        );
        assert_eq!(
            encode_keystroke(&plain("backspace"), false).as_deref(),
            Some(&[0x7f][..])
        );
        assert_eq!(
            encode_keystroke(&ks("backspace", mods(false, true, false), None), false).as_deref(),
            Some(&[0x1b, 0x7f][..])
        );
        assert_eq!(
            encode_keystroke(&plain("tab"), false).as_deref(),
            Some(b"\t".as_slice())
        );
        assert_eq!(
            encode_keystroke(&ks("tab", mods(true, false, false), None), false).as_deref(),
            Some(b"\x1b[Z".as_slice())
        );
        assert_eq!(
            encode_keystroke(&plain("escape"), false).as_deref(),
            Some(&[0x1b][..])
        );
        assert_eq!(
            encode_keystroke(&plain("space"), false).as_deref(),
            Some(b" ".as_slice())
        );
        assert_eq!(
            encode_keystroke(&ks("space", mods(false, false, true), None), false).as_deref(),
            Some(&[0x00][..])
        );

        // Ctrl+a..z
        assert_eq!(
            encode_keystroke(&ks("a", mods(false, false, true), None), false).as_deref(),
            Some(&[0x01][..])
        );
        assert_eq!(
            encode_keystroke(&ks("c", mods(false, false, true), None), false).as_deref(),
            Some(&[0x03][..])
        );
        assert_eq!(
            encode_keystroke(&ks("z", mods(false, false, true), None), false).as_deref(),
            Some(&[0x1a][..])
        );
        // Ctrl+Shift+C should not produce ETX
        assert_eq!(
            encode_keystroke(&ks("c", mods(true, false, true), None), false),
            None
        );

        // Ctrl+[\]^_@
        assert_eq!(
            encode_keystroke(&ks("[", mods(false, false, true), None), false).as_deref(),
            Some(&[0x1b][..])
        );
        assert_eq!(
            encode_keystroke(&ks("\\", mods(false, false, true), None), false).as_deref(),
            Some(&[0x1c][..])
        );
        assert_eq!(
            encode_keystroke(&ks("]", mods(false, false, true), None), false).as_deref(),
            Some(&[0x1d][..])
        );
        assert_eq!(
            encode_keystroke(&ks("^", mods(false, false, true), None), false).as_deref(),
            Some(&[0x1e][..])
        );
        assert_eq!(
            encode_keystroke(&ks("_", mods(false, false, true), None), false).as_deref(),
            Some(&[0x1f][..])
        );
        assert_eq!(
            encode_keystroke(&ks("@", mods(false, false, true), None), false).as_deref(),
            Some(&[0x00][..])
        );

        // Alt+<char>
        assert_eq!(
            encode_keystroke(&ks("b", mods(false, true, false), Some("b")), false).as_deref(),
            Some(b"\x1bb".as_slice())
        );

        // Printable key_char
        assert_eq!(
            encode_keystroke(&ks("a", Modifiers::default(), Some("a")), false).as_deref(),
            Some(b"a".as_slice())
        );

        // Never capture platform (Cmd) shortcuts
        let cmd_c = ks(
            "c",
            Modifiers {
                platform: true,
                ..Modifiers::default()
            },
            Some("c"),
        );
        assert_eq!(encode_keystroke(&cmd_c, false), None);

        let cmd_left = ks(
            "left",
            Modifiers {
                platform: true,
                ..Modifiers::default()
            },
            None,
        );
        assert_eq!(encode_keystroke(&cmd_left, false), None);
    }

    #[test]
    fn mouse_sgr_encoding() {
        let none = Modifiers::default();

        assert_eq!(
            encode_mouse_event(MouseButton::Left, MouseReportKind::Press, 0, 0, none, true)
                .as_deref(),
            Some(b"\x1b[<0;1;1M".as_slice())
        );
        assert_eq!(
            encode_mouse_event(
                MouseButton::Left,
                MouseReportKind::Release,
                0,
                0,
                none,
                true
            )
            .as_deref(),
            Some(b"\x1b[<0;1;1m".as_slice())
        );
        assert_eq!(
            encode_mouse_event(
                MouseButton::Middle,
                MouseReportKind::Press,
                9,
                19,
                mods(true, false, true),
                true
            )
            .as_deref(),
            Some(b"\x1b[<21;10;20M".as_slice())
        );
        assert_eq!(
            encode_mouse_event(
                MouseButton::Right,
                MouseReportKind::Drag,
                250,
                300,
                mods(false, true, false),
                true
            )
            .as_deref(),
            Some(b"\x1b[<42;251;301M".as_slice())
        );
        assert_eq!(
            encode_mouse_event(
                MouseButton::Left,
                MouseReportKind::WheelUp,
                4,
                9,
                none,
                true
            )
            .as_deref(),
            Some(b"\x1b[<64;5;10M".as_slice())
        );
        assert_eq!(
            encode_mouse_event(
                MouseButton::Left,
                MouseReportKind::WheelDown,
                4,
                9,
                mods(false, false, true),
                true
            )
            .as_deref(),
            Some(b"\x1b[<81;5;10M".as_slice())
        );
    }

    #[test]
    fn mouse_x10_encoding_and_clamping() {
        let none = Modifiers::default();

        assert_eq!(
            encode_mouse_event(MouseButton::Left, MouseReportKind::Press, 0, 0, none, false)
                .as_deref(),
            Some(&[0x1b, b'[', b'M', 32, 33, 33][..])
        );
        assert_eq!(
            encode_mouse_event(
                MouseButton::Right,
                MouseReportKind::Release,
                0,
                0,
                none,
                false
            )
            .as_deref(),
            Some(&[0x1b, b'[', b'M', 35, 33, 33][..])
        );
        assert_eq!(
            encode_mouse_event(
                MouseButton::Left,
                MouseReportKind::Drag,
                5,
                10,
                mods(true, false, false),
                false
            )
            .as_deref(),
            Some(&[0x1b, b'[', b'M', 32 + 36, 32 + 6, 32 + 11][..])
        );
        assert_eq!(
            encode_mouse_event(
                MouseButton::Left,
                MouseReportKind::WheelUp,
                0,
                0,
                none,
                false
            )
            .as_deref(),
            Some(&[0x1b, b'[', b'M', 32 + 64, 33, 33][..])
        );
        assert_eq!(
            encode_mouse_event(
                MouseButton::Left,
                MouseReportKind::WheelDown,
                0,
                0,
                none,
                false
            )
            .as_deref(),
            Some(&[0x1b, b'[', b'M', 32 + 65, 33, 33][..])
        );
        // Coordinates beyond 223 clamp to 223 (byte value 32 + 223 = 255).
        assert_eq!(
            encode_mouse_event(
                MouseButton::Middle,
                MouseReportKind::Press,
                300,
                400,
                none,
                false
            )
            .as_deref(),
            Some(&[0x1b, b'[', b'M', 33, 255, 255][..])
        );
        // Navigate mouse buttons are not reported.
        assert_eq!(
            encode_mouse_event(
                MouseButton::Navigate(NavigationDirection::Back),
                MouseReportKind::Press,
                0,
                0,
                none,
                true
            ),
            None
        );
    }

    #[test]
    fn resolve_right_click_respects_shift_override_and_mode() {
        // Shift always forces OpenMenu regardless of mode or selection.
        for action in [
            RightClickAction::ContextMenu,
            RightClickAction::Paste,
            RightClickAction::SmartCopyOrPaste,
        ] {
            assert_eq!(
                resolve_right_click(action, true, false),
                RightClickDecision::OpenMenu
            );
            assert_eq!(
                resolve_right_click(action, true, true),
                RightClickDecision::OpenMenu
            );
        }

        // Without Shift
        assert_eq!(
            resolve_right_click(RightClickAction::ContextMenu, false, false),
            RightClickDecision::OpenMenu
        );
        assert_eq!(
            resolve_right_click(RightClickAction::ContextMenu, false, true),
            RightClickDecision::OpenMenu
        );
        assert_eq!(
            resolve_right_click(RightClickAction::Paste, false, false),
            RightClickDecision::Paste
        );
        assert_eq!(
            resolve_right_click(RightClickAction::Paste, false, true),
            RightClickDecision::Paste
        );
        assert_eq!(
            resolve_right_click(RightClickAction::SmartCopyOrPaste, false, true),
            RightClickDecision::CopySelection
        );
        assert_eq!(
            resolve_right_click(RightClickAction::SmartCopyOrPaste, false, false),
            RightClickDecision::Paste
        );
    }

    #[test]
    fn smart_ctrl_c_and_ctrl_v_helpers() {
        let ctrl_c = ks("c", mods(false, false, true), None);
        let ctrl_upper_c = ks("C", mods(false, false, true), None);
        let ctrl_shift_c = ks("c", mods(true, false, true), None);
        let ctrl_alt_c = ks("c", mods(false, true, true), None);
        let cmd_ctrl_c = ks(
            "c",
            Modifiers {
                control: true,
                platform: true,
                ..Modifiers::default()
            },
            None,
        );

        assert!(should_smart_copy(true, &ctrl_c, true));
        assert!(should_smart_copy(true, &ctrl_upper_c, true));
        assert!(!should_smart_copy(true, &ctrl_c, false));
        assert!(!should_smart_copy(false, &ctrl_c, true));
        assert!(!should_smart_copy(true, &ctrl_shift_c, true));
        assert!(!should_smart_copy(true, &ctrl_alt_c, true));
        assert!(!should_smart_copy(true, &cmd_ctrl_c, true));

        let ctrl_v = ks("v", mods(false, false, true), None);
        let ctrl_upper_v = ks("V", mods(false, false, true), None);
        let ctrl_shift_v = ks("v", mods(true, false, true), None);
        let plain_v = ks("v", Modifiers::default(), Some("v"));

        assert!(should_smart_paste(true, &ctrl_v));
        assert!(should_smart_paste(true, &ctrl_upper_v));
        assert!(!should_smart_paste(false, &ctrl_v));
        assert!(!should_smart_paste(true, &ctrl_shift_v));
        assert!(!should_smart_paste(true, &plain_v));
        assert!(!should_smart_paste(true, &ctrl_c));
    }
}
