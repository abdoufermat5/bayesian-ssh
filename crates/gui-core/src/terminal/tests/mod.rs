mod grid;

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
    // Coalesced SessionOutput emits once while pending, while DA1 PtyWrite still round-trips via
    // write_input (advancing per-session generation twice: outer feed + DA1 echo).
    assert_eq!(
        output_events, 1,
        "expected back-to-back output notifications to coalesce to 1 event, got {output_events}"
    );
    let generation = mgr
        .get_entry(id)
        .expect("entry exists")
        .state
        .lock()
        .expect("state lock")
        .generation;
    assert_eq!(
        generation, 3,
        "expected DA query PtyWrite to round-trip via write_input (gen 1 -> 3), got {generation}"
    );

    let summary = mgr.list_sessions();
    assert_eq!(summary[0].title, "prod-shell");
}

#[test]
fn per_session_lock_coalescing_and_fast_accessors() {
    let bus = EventBus::new();
    let mut rx = bus.subscribe();
    let mgr = SessionManager::new(bus);

    let id_a = mgr.open_virtual_session(
        "alpha".into(),
        "ssh://ops@alpha:22".into(),
        PqcBadge::Unknown,
        false,
        40,
        5,
        "a0\r\na1\r\na2\r\na3\r\na4\r\na5\r\na6\r\na7",
    );
    let id_b = mgr.open_virtual_session(
        "beta".into(),
        "ssh://ops@beta:22".into(),
        PqcBadge::Unknown,
        true,
        40,
        5,
        "beta-ready\r\n",
    );

    // Holding session A's state lock must not block reads or writes on session B.
    let entry_a = mgr.get_entry(id_a).expect("entry a");
    let _hold_a = entry_a.state.lock().expect("lock a");
    assert_eq!(mgr.display_offset(id_b), 0);
    let summary_b = mgr.session_summary(id_b).expect("summary b");
    assert_eq!(summary_b.title, "beta");
    assert!(summary_b.is_prod);
    mgr.feed_output(id_b, b"line-from-b\r\n");
    drop(_hold_a);

    assert!(mgr.session_summary(Uuid::new_v4()).is_none());
    assert_eq!(mgr.display_offset(Uuid::new_v4()), 0);

    // Verify fast display_offset tracks scrolling without grid snapshot.
    assert_eq!(mgr.display_offset(id_a), 0);
    mgr.scroll_display(id_a, 2);
    assert_eq!(mgr.display_offset(id_a), 2);

    // Drain any prior events, then snapshot session A to clear pending flag.
    let palette = ThemeId::AetherNight.palette();
    let _ = mgr.snapshot_grid_shared(id_a, &palette);
    while rx.try_recv().is_ok() {}

    // Burst of 50 chunks must coalesce into exactly 1 SessionOutput event.
    for i in 0..50 {
        mgr.feed_output(id_a, format!("burst-{i}\r\n").as_bytes());
    }
    let mut burst_events = 0usize;
    while let Ok(ev) = rx.try_recv() {
        if matches!(ev, CoreEvent::SessionOutput { session_id, .. } if session_id == id_a) {
            burst_events += 1;
        }
    }
    assert_eq!(burst_events, 1, "expected 50-chunk burst to coalesce to 1");

    // Snapshotting clears pending flag BEFORE reading so the next chunk emits immediately.
    let snap = mgr.snapshot_grid_shared(id_a, &palette).expect("snap a");
    assert!(snap.cols == 40);
    mgr.feed_output(id_a, b"final-frame\r\n");
    let mut post_events = 0usize;
    while let Ok(ev) = rx.try_recv() {
        if matches!(ev, CoreEvent::SessionOutput { session_id, .. } if session_id == id_a) {
            post_events += 1;
        }
    }
    assert_eq!(
        post_events, 1,
        "expected fresh SessionOutput after snapshot_grid_shared cleared pending flag"
    );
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
