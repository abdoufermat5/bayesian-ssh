use super::*;
use crate::events::CoreEvent;
use crate::theme::ThemeId;

#[test]
fn virtual_session_renders_ansi_resizes_and_tracks_osc133() {
    let bus = EventBus::new();
    let mgr = SessionManager::new(bus);
    let id = mgr.open_virtual_session(
        "prod-db-01".into(),
        "ssh://pg@prod-db-01:22".into(),
        PqcBadge::PostQuantum {
            algorithm: "mlkem768x25519-sha256".into(),
        },
        true,
        80,
        24,
        "\x1b[1mREADY\x1b[0m\r\n",
    );

    let palette = ThemeId::AetherNight.palette();
    let snap = mgr.snapshot_grid(id, &palette).expect("snapshot exists");
    assert_eq!(snap.cols, 80);
    assert_eq!(snap.rows, 24);
    assert_eq!(snap.lines[0][0].ch, 'R');
    assert!(snap.lines[0][0].bold);
    assert!(snap.show_cursor);
    assert_eq!(snap.cursor_shape, TerminalCursorShape::Block);
    assert_eq!(snap.lines[0][4].ch, 'Y');

    mgr.feed_output(
        id,
        b"\x1b]7;file://prod-db-01/var/lib/postgresql\x07\x1b]133;A\x07\x1b]133;B\x07pg_ctl status\x1b]133;C\x07no server running\n\x1b]133;D;3\x07",
    );
    mgr.resize(id, 100, 30).expect("resize ok");

    let resized = mgr.snapshot_grid(id, &palette).expect("resized snapshot");
    assert_eq!(resized.cols, 100);
    assert_eq!(resized.rows, 30);

    let sessions = mgr.list_sessions();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].cwd.as_deref(), Some("/var/lib/postgresql"));
    let err = sessions[0].last_error_block.as_ref().expect("error block");
    assert_eq!(err.command, "pg_ctl status");
    assert_eq!(err.exit_code, Some(3));
}

#[test]
fn scroll_display_and_extract_text() {
    let bus = EventBus::new();
    let mut rx = bus.subscribe();
    let mgr = SessionManager::new(bus);
    let id = mgr.open_virtual_session(
        "scroll-test".into(),
        "local://shell".into(),
        PqcBadge::Unknown,
        false,
        40,
        5,
        "line-00\r\nline-01\r\nline-02\r\nline-03\r\nline-04\r\nline-05\r\nline-06\r\nline-07",
    );

    assert_eq!(mgr.grid_dimensions(id), Some((40, 5)));

    // Live viewport shows the last 5 lines: line-03 .. line-07.
    let extracted = mgr.extract_text(id, (0, 0), (6, 1));
    assert_eq!(extracted, "line-03\nline-04");
    // Reversed coordinates should normalize identically.
    let reversed = mgr.extract_text(id, (6, 1), (0, 0));
    assert_eq!(reversed, "line-03\nline-04");

    // Scroll up 3 lines into scrollback history so line-00 becomes visible at row 0.
    mgr.scroll_display(id, 3);
    let event = rx.try_recv().expect("scroll emits session output event");
    assert!(matches!(
        event,
        CoreEvent::SessionOutput { session_id, bytes } if session_id == id && bytes.is_empty()
    ));

    let palette = ThemeId::AetherNight.palette();
    let scrolled = mgr.snapshot_grid(id, &palette).expect("scrolled snapshot");
    let first_row: String = scrolled.lines[0].iter().map(|c| c.ch).collect();
    assert!(first_row.starts_with("line-00"), "got: {first_row:?}");
    assert_eq!(mgr.extract_text(id, (0, 0), (6, 0)), "line-00");
}

#[test]
fn snapshot_grid_shared_reuses_arc_and_invalidates_on_mutations() {
    let bus = EventBus::new();
    let mgr = SessionManager::new(bus);
    let id = mgr.open_virtual_session(
        "cache-test".into(),
        "local://shell".into(),
        PqcBadge::Unknown,
        false,
        80,
        24,
        "initial output\r\n",
    );

    let dark = ThemeId::AetherNight.palette();
    let light = ThemeId::AtelierPorcelain.palette();

    let snap_a = mgr.snapshot_grid_shared(id, &dark).expect("snap a");
    let snap_b = mgr.snapshot_grid_shared(id, &dark).expect("snap b");
    assert!(
        Arc::ptr_eq(&snap_a, &snap_b),
        "unchanged grid with same theme must hit O(1) Arc cache"
    );

    // Theme change invalidates cache.
    let snap_light = mgr.snapshot_grid_shared(id, &light).expect("snap light");
    assert!(!Arc::ptr_eq(&snap_a, &snap_light));

    // PTY output invalidates cache.
    let snap_dark_again = mgr.snapshot_grid_shared(id, &dark).expect("snap dark");
    mgr.feed_output(id, b"more text\r\n");
    let snap_after_output = mgr
        .snapshot_grid_shared(id, &dark)
        .expect("snap after feed");
    assert!(!Arc::ptr_eq(&snap_dark_again, &snap_after_output));

    // Resize invalidates cache.
    mgr.resize(id, 100, 30).expect("resize");
    let snap_after_resize = mgr
        .snapshot_grid_shared(id, &dark)
        .expect("snap after resize");
    assert!(!Arc::ptr_eq(&snap_after_output, &snap_after_resize));
    assert_eq!((snap_after_resize.cols, snap_after_resize.rows), (100, 30));
}

#[test]
fn listener_handles_osc52_title_bell_and_da_pty_write() {
    use alacritty_terminal::event::{Event, EventListener};

    let queue = Arc::new(Mutex::new(Vec::new()));
    let listener = SessionEventListener::new(Arc::clone(&queue));
    listener.send_event(Event::PtyWrite("\x1b[?6c".into()));
    listener.send_event(Event::Bell);
    let direct = queue.lock().expect("queue lock").clone();
    assert_eq!(
        direct,
        vec![
            TermSideEffect::PtyWrite("\x1b[?6c".into()),
            TermSideEffect::Bell,
        ]
    );

    let bus = EventBus::new();
    let mut rx = bus.subscribe();
    let mgr = SessionManager::new(bus);
    let id = mgr.open_virtual_session(
        "initial".into(),
        "local://shell".into(),
        PqcBadge::Unknown,
        false,
        80,
        24,
        "",
    );

    // Trigger OSC 52 store ("hello"), OSC 52 load, OSC 0 title, bell, and DA1 query.
    mgr.feed_output(
        id,
        b"\x1b]52;c;aGVsbG8=\x07\x1b]52;c;?\x07\x1b]0;prod-shell\x07\x07\x1b[c",
    );

    let mut saw_clip_write = false;
    let mut saw_clip_read = false;
    let mut saw_title = false;
    let mut saw_bell = false;
    let mut output_events = 0usize;
    while let Ok(ev) = rx.try_recv() {
        match ev {
            CoreEvent::TerminalClipboardWrite { session_id, text } if session_id == id => {
                assert_eq!(text, "hello");
                saw_clip_write = true;
            }
            CoreEvent::TerminalClipboardReadRequest { session_id } if session_id == id => {
                saw_clip_read = true;
            }
            CoreEvent::TerminalTitleChanged { session_id, title } if session_id == id => {
                assert_eq!(title, "prod-shell");
                saw_title = true;
            }
            CoreEvent::TerminalBell { session_id } if session_id == id => {
                saw_bell = true;
            }
            CoreEvent::SessionOutput { session_id, .. } if session_id == id => {
                output_events += 1;
            }
            _ => {}
        }
    }

    assert!(saw_clip_write, "expected OSC 52 clipboard write event");
    assert!(saw_clip_read, "expected OSC 52 clipboard read request");
    assert!(saw_title, "expected title changed event");
    assert!(saw_bell, "expected bell event");
    // One SessionOutput for the original feed plus one for DA1 PtyWrite echo on virtual session.
    assert!(
        output_events >= 2,
        "expected DA query PtyWrite to round-trip via write_input, got {output_events} output events"
    );

    let summary = mgr.list_sessions();
    assert_eq!(summary[0].title, "prod-shell");
}

#[test]
fn scrollback_config_clamping_and_clear_scrollback() {
    let bus = EventBus::new();
    let mgr = SessionManager::new(bus);

    // Clamped to MIN_SCROLLBACK_LINES (100).
    mgr.set_scrollback_lines(10);
    let mut banner = String::new();
    for i in 0..180 {
        banner.push_str(&format!("hist-{i:03}\r\n"));
    }
    let id = mgr.open_virtual_session(
        "sb-test".into(),
        "local://shell".into(),
        PqcBadge::Unknown,
        false,
        40,
        5,
        &banner,
    );

    let palette = ThemeId::AetherNight.palette();
    let snap = mgr.snapshot_grid(id, &palette).expect("snapshot");
    assert_eq!(snap.history_size, MIN_SCROLLBACK_LINES);

    mgr.scroll_to_top(id);
    let top_snap = mgr.snapshot_grid(id, &palette).expect("top snapshot");
    assert_eq!(top_snap.display_offset, MIN_SCROLLBACK_LINES);

    mgr.clear_scrollback(id);
    let cleared = mgr.snapshot_grid(id, &palette).expect("cleared snapshot");
    assert_eq!(cleared.history_size, 0);
    assert_eq!(cleared.display_offset, 0);
}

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
