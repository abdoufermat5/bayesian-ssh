//! Unit tests for terminal mouse reporting, right-click resolution, and smart Ctrl+C/V helpers.

mod keys;

use bssh_gui_core::settings_store::RightClickAction;
use gpui::{Keystroke, Modifiers, MouseButton, NavigationDirection};

use super::{
    MouseReportKind, RightClickDecision, encode_mouse_event, resolve_right_click,
    should_smart_copy, should_smart_paste,
};

pub(super) fn ks(key: &str, modifiers: Modifiers, key_char: Option<&str>) -> Keystroke {
    Keystroke {
        modifiers,
        key: key.to_owned(),
        key_char: key_char.map(str::to_owned),
    }
}

pub(super) fn plain(key: &str) -> Keystroke {
    ks(key, Modifiers::default(), None)
}

pub(super) fn mods(shift: bool, alt: bool, control: bool) -> Modifiers {
    Modifiers {
        shift,
        alt,
        control,
        ..Modifiers::default()
    }
}

#[test]
fn mouse_sgr_encoding() {
    let none = Modifiers::default();

    assert_eq!(
        encode_mouse_event(MouseButton::Left, MouseReportKind::Press, 0, 0, none, true).as_deref(),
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
        encode_mouse_event(MouseButton::Left, MouseReportKind::Press, 0, 0, none, false).as_deref(),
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
