//! Unit tests for `encode_keystroke` across function, navigation, editing, and modifier keys.

use gpui::Modifiers;

use super::super::encode_keystroke;
use super::{ks, mods, plain};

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
