use crate::events::{EventBus, PqcBadge};
use crate::terminal::hyperlinks::detect_row_urls;
use crate::terminal::{GridPoint, SessionManager, TerminalSearchMatch};
use crate::theme::ThemeId;

#[test]
fn grid_selection_and_coordinates_across_scroll_offsets() {
    let bus = EventBus::new();
    let mgr = SessionManager::new(bus);
    // open_virtual_session clamps rows to at least 5; 7 lines -> 2 history (-2, -1) + 5 screen (0..=4).
    let id = mgr.open_virtual_session(
        "sel-test".into(),
        "local://shell".into(),
        PqcBadge::Unknown,
        false,
        40,
        5,
        "row-0\r\nrow-1\r\nrow-2\r\nrow-3\r\nrow-4\r\nrow-5\r\nrow-6",
    );

    // Active viewport shows row-2..row-6 (grid lines 0..4). History has row-0 (-2), row-1 (-1).
    let (all_start, all_end) = mgr.select_all_range(id).expect("select all range");
    assert_eq!(all_start, GridPoint { line: -2, col: 0 });
    assert_eq!(all_end, GridPoint { line: 4, col: 39 });
    assert_eq!(
        mgr.extract_text_grid(id, all_start, all_end),
        "row-0\nrow-1\nrow-2\nrow-3\nrow-4\nrow-5\nrow-6"
    );

    // Reversed endpoints produce the same text.
    assert_eq!(
        mgr.extract_text_grid(
            id,
            GridPoint { line: 1, col: 4 },
            GridPoint { line: -2, col: 0 }
        ),
        "row-0\nrow-1\nrow-2\nrow-3"
    );

    // Round-trip viewport <-> grid coordinates while scrolled.
    assert_eq!(
        mgr.grid_point_to_viewport(id, GridPoint { line: -1, col: 2 }),
        None
    );
    mgr.scroll_to_offset(id, 2);
    assert_eq!(
        mgr.viewport_to_grid_point(id, 2, 1),
        Some(GridPoint { line: -1, col: 2 })
    );
    assert_eq!(
        mgr.grid_point_to_viewport(id, GridPoint { line: -1, col: 2 }),
        Some((2, 1))
    );

    mgr.scroll_to_bottom(id);
    assert_eq!(
        mgr.viewport_to_grid_point(id, 0, 0),
        Some(GridPoint { line: 0, col: 0 })
    );
}

#[test]
fn search_scrollback_literal_case_and_regex() {
    let bus = EventBus::new();
    let mgr = SessionManager::new(bus);
    // open_virtual_session clamps rows to at least 5; 7 lines -> 2 history (-2, -1) + 5 screen (0..=4).
    let id = mgr.open_virtual_session(
        "search-test".into(),
        "local://shell".into(),
        PqcBadge::Unknown,
        false,
        40,
        5,
        "Alpha boot\r\nerror 404\r\nERROR 500\r\nok fine\r\nalpha end\r\ntail 1\r\ntail 2",
    );

    // Case-insensitive literal across history (-1) and screen (0).
    let ci = mgr.search_scrollback(id, "error", false, false);
    assert_eq!(
        ci,
        vec![
            TerminalSearchMatch {
                line: -1,
                start_col: 0,
                end_col: 5,
            },
            TerminalSearchMatch {
                line: 0,
                start_col: 0,
                end_col: 5,
            },
        ]
    );

    // Case-sensitive literal.
    let cs = mgr.search_scrollback(id, "ERROR", true, false);
    assert_eq!(
        cs,
        vec![TerminalSearchMatch {
            line: 0,
            start_col: 0,
            end_col: 5,
        }]
    );

    // Regex mode.
    let re = mgr.search_scrollback(id, r"error\s+\d{3}", false, true);
    assert_eq!(re.len(), 2);
    assert_eq!(re[0].end_col - re[0].start_col, 9);

    // Invalid regex returns empty without panicking.
    assert!(
        mgr.search_scrollback(id, "[unclosed", false, true)
            .is_empty()
    );

    // Jumping to a history match scrolls it into the viewport.
    mgr.scroll_to_line(id, -2);
    assert_eq!(
        mgr.grid_point_to_viewport(id, GridPoint { line: -2, col: 0 }),
        Some((0, 0))
    );
}

#[test]
fn detect_row_urls_and_osc8_hyperlink_at() {
    let urls = detect_row_urls(
        "see (https://en.wikipedia.org/wiki/Foo_(bar))., http://example.com:8080/x! and file:///tmp/a.rs:12;",
    );
    assert_eq!(urls.len(), 3);
    assert_eq!(
        urls[0].2.as_ref(),
        "https://en.wikipedia.org/wiki/Foo_(bar)"
    );
    assert_eq!(urls[1].2.as_ref(), "http://example.com:8080/x");
    assert_eq!(urls[2].2.as_ref(), "file:///tmp/a.rs:12");

    // Prefix glued onto alnum should not match.
    assert!(detect_row_urls("foohttp://example.com").is_empty());

    let bus = EventBus::new();
    let mgr = SessionManager::new(bus);
    let id = mgr.open_virtual_session(
        "link-test".into(),
        "local://shell".into(),
        PqcBadge::Unknown,
        false,
        80,
        5,
        "visit https://bssh.dev/docs.\r\n\x1b]8;;https://osc8.example/path\x07click here\x1b]8;;\x07",
    );

    let palette = ThemeId::AetherNight.palette();
    let snap = mgr.snapshot_grid(id, &palette).expect("snapshot");
    assert_eq!(
        snap.lines[0][6].hyperlink.as_deref(),
        Some("https://bssh.dev/docs")
    );
    assert_eq!(snap.lines[0][27].hyperlink, None); // trailing period stripped
    assert_eq!(
        snap.lines[1][0].hyperlink.as_deref(),
        Some("https://osc8.example/path")
    );

    assert_eq!(
        mgr.hyperlink_at(id, 8, 0).as_deref(),
        Some("https://bssh.dev/docs")
    );
    assert_eq!(mgr.hyperlink_at(id, 27, 0), None);
    assert_eq!(
        mgr.hyperlink_at(id, 3, 1).as_deref(),
        Some("https://osc8.example/path")
    );
}

#[test]
fn format_paste_bytes_bracketed_sanitizes_and_trims() {
    let bus = EventBus::new();
    let mgr = SessionManager::new(bus);
    let id = mgr.open_virtual_session(
        "paste-test".into(),
        "local://shell".into(),
        PqcBadge::Unknown,
        false,
        80,
        10,
        "",
    );

    // Without bracketed paste mode.
    assert_eq!(
        mgr.format_paste_bytes(id, "ls -la\r\n", true),
        b"ls -la".to_vec()
    );
    assert_eq!(
        mgr.format_paste_bytes(id, "ls -la\n", false),
        b"ls -la\n".to_vec()
    );

    // Enable bracketed paste (\x1b[?2004h) + verify flags.
    mgr.feed_output(id, b"\x1b[?2004h");
    assert!(mgr.mode_flags(id).bracketed_paste);

    let sanitized = mgr.format_paste_bytes(id, "safe\x1b[201~evil\n", true);
    assert_eq!(sanitized, b"\x1b[200~safeevil\x1b[201~".to_vec());

    // Disable bracketed paste (\x1b[?2004l).
    mgr.feed_output(id, b"\x1b[?2004l");
    assert!(!mgr.mode_flags(id).bracketed_paste);
}

#[test]
#[ignore = "manual performance benchmark"]
fn perf_snapshot_and_feed_baseline() {
    use std::time::Instant;

    let bus = EventBus::new();
    let _rx = bus.subscribe();
    let mgr = SessionManager::new(bus);
    let mut banner = String::new();
    for i in 0..40 {
        banner.push_str(&format!(
            "\x1b[32mops@prod-api-01\x1b[0m \x1b[36m/srv/bssh\x1b[0m row-{i:02} mlkem768x25519-sha256 OK 0 14ms\r\n"
        ));
    }
    let id = mgr.open_virtual_session(
        "bench".into(),
        "ssh://ops@prod-api-01:22".into(),
        PqcBadge::PostQuantum {
            algorithm: "mlkem768x25519-sha256".into(),
        },
        true,
        120,
        40,
        &banner,
    );
    let palette = ThemeId::AetherNight.palette();

    // Measure 500 consecutive unchanged-grid snapshots via generation-cached shared API.
    let t0 = Instant::now();
    let mut checksum = 0usize;
    for _ in 0..500 {
        let snap = mgr.snapshot_grid_shared(id, &palette).expect("snap");
        checksum = checksum.wrapping_add(snap.lines.len() + snap.cursor_col);
    }
    let snap_us = t0.elapsed().as_micros();

    // Measure 2,000 PTY output chunks fed through feed_output (high-volume terminal stream).
    let chunk =
        b"\x1b[32m2026-12-27 INFO\x1b[0m bssh-gateway pod=7d9f8c status=Running latency=1.4ms\r\n";
    let t1 = Instant::now();
    for _ in 0..2_000 {
        mgr.feed_output(id, chunk);
    }
    let feed_us = t1.elapsed().as_micros();

    // Measure 1,000 list_sessions calls.
    let t2 = Instant::now();
    for _ in 0..1_000 {
        let s = mgr.list_sessions();
        checksum = checksum.wrapping_add(s.len());
    }
    let list_us = t2.elapsed().as_micros();

    eprintln!(
        "PERF_RESULT snapshot_500_us={snap_us} ({:.2} us/frame) feed_2000_us={feed_us} ({:.2} us/chunk) list_1000_us={list_us} checksum={checksum}",
        snap_us as f64 / 500.0,
        feed_us as f64 / 2000.0,
    );
}
