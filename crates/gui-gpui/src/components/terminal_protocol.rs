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
#[path = "terminal_protocol_tests/mod.rs"]
mod tests;
