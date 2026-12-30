use super::*;
use crate::theme::ThemeId;

const SAMPLE_CAST: &str = r#"{"version": 2, "width": 60, "height": 10, "timestamp": 1700000000}
[0.5, "o", "\u001b[1;32mSTEP1\u001b[0m\r\n"]
[1.0, "m", "deploy-check"]
[2.0, "o", "\u001b]133;A\u0007\u001b]133;B\u0007kubectl get pods\u001b]133;C\u0007STEP2\r\n"]
[4.0, "o", "DONE\r\n"]
"#;

#[test]
fn parses_cast_and_extracts_explicit_and_osc133_markers() {
    let mut player = ReplayPlayer::new();
    assert!(!player.is_loaded());
    player.load_cast_str(SAMPLE_CAST).expect("load ok");
    assert!(player.is_loaded());
    assert!((player.duration_secs() - 4.0).abs() < 1e-6);
    assert_eq!(player.markers().len(), 2);
    assert_eq!(player.markers()[0].label, "deploy-check");
    assert!((player.markers()[0].timestamp_secs - 1.0).abs() < 1e-6);
    assert_eq!(player.markers()[1].label, "kubectl get pods");

    assert!(
        player
            .load_cast_str(r#"{"version": 1, "width": 80, "height": 24}"#)
            .is_err()
    );
}

#[test]
fn step_progression_speed_and_seek_forward_backward() {
    let mut player = ReplayPlayer::new();
    player.load_cast_str(SAMPLE_CAST).expect("load ok");
    player.set_speed(2.0);
    assert!((player.speed() - 2.0).abs() < 1e-6);

    assert!(player.step(0.3));
    let lines = player.plain_text_lines();
    assert_eq!(lines[0], "STEP1");
    assert_eq!(lines[1], "");

    assert!(!player.step(5.0));
    assert!((player.progress_fraction() - 1.0).abs() < 1e-4);
    assert!(player.plain_text_lines().iter().any(|l| l.contains("DONE")));

    player.seek(0.25);
    assert!((player.current_time_secs() - 1.0).abs() < 1e-6);
    let rewound = player.plain_text_lines();
    assert_eq!(rewound[0], "STEP1");
    assert!(!rewound.iter().any(|l| l.contains("STEP2")));
    assert!(!rewound.iter().any(|l| l.contains("DONE")));
}

#[test]
fn grid_snapshot_resolves_ansi_bold_and_theme_colors() {
    let mut player = ReplayPlayer::new();
    player.load_cast_str(SAMPLE_CAST).expect("load ok");
    player.seek(0.25);

    let palette = ThemeId::AetherNight.palette();
    let snap = player.snapshot_grid(&palette);
    assert_eq!(snap.cols, 60);
    assert_eq!(snap.rows, 10);
    assert_eq!(snap.lines[0][0].ch, 'S');
    assert!(snap.lines[0][0].bold);
    assert_eq!(snap.lines[0][0].fg, palette.status_ok);
}

#[test]
fn duration_uses_header_when_longer_than_events() {
    let cast = r#"{"version": 2, "width": 80, "height": 24, "duration": 18.5}
[0.5, "o", "hello\r\n"]
[3.2, "o", "done\r\n"]
"#;
    let mut player = ReplayPlayer::new();
    player.load_cast_str(cast).expect("load ok");
    assert!((player.duration_secs() - 18.5).abs() < 1e-6);
}

#[test]
fn duration_uses_events_when_longer_than_header() {
    let cast = r#"{"version": 2, "width": 80, "height": 24, "duration": 2.0}
[0.5, "o", "step1\r\n"]
[9.75, "o", "step2\r\n"]
"#;
    let mut player = ReplayPlayer::new();
    player.load_cast_str(cast).expect("load ok");
    assert!((player.duration_secs() - 9.75).abs() < 1e-6);
}

#[test]
fn duration_preserves_sub_second_precision() {
    let cast = r#"{"version": 2, "width": 80, "height": 24}
[0.000015, "o", "$ uptime\r\n"]
[0.000042, "o", "up 4 days\r\n"]
[0.42, "o", "[exit 0]\r\n"]
"#;
    let mut player = ReplayPlayer::new();
    player.load_cast_str(cast).expect("load ok");
    assert!((player.duration_secs() - 0.42).abs() < 1e-6);

    let micro_cast = r#"{"version": 2, "width": 80, "height": 24}
[0.000008, "o", "$ uname\r\n"]
[0.000031, "o", "Linux\r\n"]
"#;
    player.load_cast_str(micro_cast).expect("load ok");
    assert!((player.duration_secs() - 0.000031).abs() < 1e-9);
}

#[test]
fn duration_ignores_negative_and_absurd_outlier_timestamps() {
    let cast = r#"{"version": 2, "width": 80, "height": 24, "duration": -5.0}
[-3.5, "o", "bad-neg\r\n"]
[1.2, "o", "valid1\r\n"]
[2.8, "o", "valid2\r\n"]
[1798467784.0, "o", "epoch-outlier\r\n"]
"#;
    let mut player = ReplayPlayer::new();
    player.load_cast_str(cast).expect("load ok");
    assert!((player.duration_secs() - 2.8).abs() < 1e-6);
    assert!(player.has_frames());
}

#[test]
fn probe_cast_duration_matches_player_duration() {
    let dir = std::env::temp_dir();
    let path = dir.join(format!("bssh_probe_test_{}.cast", std::process::id()));
    let cast = r#"{"version": 2, "width": 80, "height": 24, "duration": 0.45}
[0.00001, "o", "$ ls\r\n"]
[0.12, "o", "file.txt\r\n"]
[1798467784.0, "o", "outlier\r\n"]
"#;
    fs::write(&path, cast).expect("write temp cast");
    let probed = probe_cast_duration(&path);
    let _ = fs::remove_file(&path);
    assert_eq!(probed, Some(0.45));
}

#[test]
fn seek_tail_probe_matches_full_scan_and_speeds_up_large_casts() {
    use std::io::Write;
    use std::time::Instant;

    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("large_session.cast");
    {
        let mut f = fs::File::create(&path).expect("create cast");
        writeln!(
            f,
            r#"{{"version": 2, "width": 120, "height": 40, "timestamp": 1700000000, "title": "prod-web-01"}}"#
        )
        .unwrap();
        // Write 12,000 events (~900 KiB) so file comfortably exceeds HEAD_PROBE_BYTES (64 KiB).
        for i in 1..=12_000u64 {
            let ts = i as f64 * 0.025;
            writeln!(
                f,
                r#"[{ts:.3}, "o", "line-{i:05}: checking cluster pod health status OK\r\n"]"#
            )
            .unwrap();
        }
        f.flush().unwrap();
    }

    let t_full = Instant::now();
    let full_dur = super::duration::probe_cast_duration_full_scan(&path).expect("full scan");
    let full_elapsed = t_full.elapsed();

    let t_tail = Instant::now();
    let tail_dur = super::duration::probe_cast_duration_uncached(&path).expect("seek-tail");
    let tail_elapsed = t_tail.elapsed();

    assert!(
        (full_dur - tail_dur).abs() < 1e-9,
        "seek-tail {tail_dur} != full-scan {full_dur}"
    );
    assert!((tail_dur - 300.0).abs() < 1e-6);

    // Cached call must match and return immediately.
    let cached_dur = probe_cast_duration(&path).expect("cached probe");
    assert!((cached_dur - full_dur).abs() < 1e-9);
    let cached_probe = probe_cast_file(&path).expect("cached metadata");
    assert_eq!(cached_probe.title.as_deref(), Some("prod-web-01"));
    assert_eq!(cached_probe.timestamp, 1_700_000_000);
    assert!(!cached_probe.preview_lines.is_empty());

    assert!(
        tail_elapsed < full_elapsed,
        "expected seek-tail ({tail_elapsed:?}) to be faster than full scan ({full_elapsed:?})"
    );
}

#[test]
fn replay_player_generation_advances_only_on_frame_change_and_caches_snapshot() {
    let mut player = ReplayPlayer::new();
    assert_eq!(player.generation(), 0);

    player.load_cast_str(SAMPLE_CAST).expect("load ok");
    let gen_after_load = player.generation();
    assert!(gen_after_load > 0);

    let dark = ThemeId::AetherNight.palette();
    let light = ThemeId::AtelierPorcelain.palette();

    let snap_a = player.snapshot_grid_cached(&dark);
    let snap_b = player.snapshot_grid_cached(&dark);
    assert!(Arc::ptr_eq(&snap_a, &snap_b));

    // Stepping by 0.1s (t = 0.1 < first frame at 0.5s) must NOT bump generation or invalidate cache.
    assert!(player.step(0.1));
    assert_eq!(player.generation(), gen_after_load);
    let snap_idle = player.snapshot_grid_cached(&dark);
    assert!(Arc::ptr_eq(&snap_a, &snap_idle));

    // Stepping across t = 0.5s applies frame 0, bumps generation, and invalidates cache.
    assert!(player.step(0.5));
    let gen_after_frame = player.generation();
    assert_eq!(gen_after_frame, gen_after_load + 1);
    let snap_after_frame = player.snapshot_grid_cached(&dark);
    assert!(!Arc::ptr_eq(&snap_a, &snap_after_frame));

    // Palette change rebuilds snapshot without bumping player generation.
    let snap_light = player.snapshot_grid_cached(&light);
    assert!(!Arc::ptr_eq(&snap_after_frame, &snap_light));
    assert_eq!(player.generation(), gen_after_frame);

    // Seeking bumps generation and invalidates snapshot cache.
    player.seek(0.0);
    assert!(player.generation() > gen_after_frame);
}
