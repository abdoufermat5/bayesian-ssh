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
