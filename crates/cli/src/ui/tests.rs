use super::*;
use unicode_width::UnicodeWidthStr;

#[test]
fn plain_style_has_no_escape_codes() {
    let s = Style::plain();
    assert!(!s.color);
    assert!(s.unicode);
    assert_eq!(s.paint(Tone::Bad, "error"), "error");
    assert_eq!(s.paint(Tone::Strong, "title"), "title");
    assert_eq!(s.label("status"), "STATUS");
    assert_eq!(s.mark(Glyph::Ok), "✓");
    assert_eq!(s.facts(&["a", "", "b"]), "a · b");
    assert_eq!(
        heading(&s, "Connections", Some("3 total")),
        "Connections  3 total"
    );
    assert_eq!(heading(&s, "Connections", None), "Connections");
    assert_eq!(heading(&s, "Connections", Some("")), "Connections");
}

#[test]
fn table_aligns_ansi_colored_cells_accurately() {
    let color_style = Style {
        color: true,
        unicode: true,
    };
    let mut t = Table::new(&["Name", "Status", "Latency"]).align_right(2);
    assert!(t.is_empty());

    t.row(vec![
        color_style.paint(Tone::Strong, "web-prod"),
        color_style.paint(Tone::Ok, "✓ ok"),
        "12 ms".into(),
    ]);
    t.row(vec![
        "db".into(),
        color_style.paint(Tone::Bad, "✗ failed"),
        "1200 ms".into(),
    ]);
    assert!(!t.is_empty());

    let rendered = t.render_with_width(&color_style, 80);
    let plain_lines: Vec<String> = rendered.lines().map(strip_ansi).collect();
    assert_eq!(plain_lines.len(), 4);
    assert_eq!(plain_lines[0], "NAME      STATUS    LATENCY");
    assert_eq!(plain_lines[1], "─".repeat(plain_lines[0].width()));
    assert_eq!(plain_lines[2], "web-prod  ✓ ok        12 ms");
    assert_eq!(plain_lines[3], "db        ✗ failed  1200 ms");
}

#[test]
fn table_clamps_to_max_width_and_preserves_ansi_reset() {
    let color_style = Style {
        color: true,
        unicode: true,
    };
    let mut t = Table::new(&["Host", "Description"]);
    t.row(vec![
        "web-prod".into(),
        color_style.paint(
            Tone::Dim,
            "a very long description that exceeds the available width budget",
        ),
    ]);

    let rendered = t.render_with_width(&color_style, 30);
    for line in rendered.lines() {
        assert!(
            display_width(line) <= 30,
            "line exceeded 30 cols: {:?} (width {})",
            strip_ansi(line),
            display_width(line)
        );
    }
    let data_line = rendered.lines().nth(2).unwrap();
    assert!(data_line.ends_with("\x1b[0m"));
    assert!(strip_ansi(data_line).ends_with('…'));
}

#[test]
fn table_ascii_fallback_uses_ascii_rule_and_ellipsis() {
    let ascii = Style {
        color: false,
        unicode: false,
    };
    let mut t = Table::new(&["Name", "Host"]);
    t.row(vec![
        "app".into(),
        "very-long-hostname.internal.example.com".into(),
    ]);

    let rendered = t.render_with_width(&ascii, 24);
    let lines: Vec<&str> = rendered.lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[1].chars().all(|c| c == '-'));
    assert!(lines[2].ends_with("..."));
    assert!(lines.iter().all(|l| display_width(l) <= 24));
}

#[test]
fn kv_list_pads_keys_uniformly() {
    let plain = Style::plain();
    let mut kv = KvList::new();
    assert!(kv.is_empty());
    kv.push("ID", "42");
    kv.push("Agent forwarding", "Disabled");
    kv.push("Host", "10.0.1.5:22");
    assert!(!kv.is_empty());

    let out = kv.render(&plain);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines,
        vec![
            "  ID                42",
            "  Agent forwarding  Disabled",
            "  Host              10.0.1.5:22",
        ]
    );

    let colored = Style {
        color: true,
        unicode: true,
    };
    let colored_lines: Vec<String> = kv.render(&colored).lines().map(strip_ansi).collect();
    assert_eq!(colored_lines, lines);
}

#[test]
fn ids_and_durations_read_like_people_write_them() {
    assert_eq!(short_id("change-696de2f2"), "696de2f2");
    assert_eq!(short_id("dddbee19-f151-4ee0-8473-93924f35e1d4"), "dddbee19");
    assert_eq!(duration_ms(182), "0.2 s");
    assert_eq!(duration_ms(12_000), "12 s");
    assert_eq!(duration_ms(110_000), "1 min 50 s");
}

#[test]
fn expiry_and_age_are_relative() {
    let now = DateTime::parse_from_rfc3339("2026-10-24T17:24:50Z")
        .unwrap()
        .with_timezone(&Utc);
    assert_eq!(expires_in("2026-10-24T17:29:31Z", now), "4:41");
    assert_eq!(expires_in("2026-10-24T17:00:00Z", now), "expired");
    assert_eq!(ago("2026-10-24T17:22:50Z", now), "2 min ago");
}

#[test]
fn wrap_and_truncate_respect_width() {
    assert_eq!(truncate("abcdefghij", 6), "abcde…");
    assert_eq!(truncate("服务器生产环境", 3), "服…");
    assert_eq!(truncate("服务器生产环境", 5), "服务…");
    assert_eq!(truncate("abc", 0), "");
    let lines = wrap("one two three four five six", 10, 2);
    assert!(lines.iter().all(|l| l.width() <= 10), "{lines:?}");
    assert!(lines[1].starts_with("  "));
}

#[test]
fn clock_hm_formats_hours_and_minutes() {
    let ts = "2026-10-24T17:24:31Z";
    assert_eq!(&clock(ts)[..5], &clock_hm(ts));
}

#[test]
fn truncate_for_supports_ascii_fallback() {
    assert_eq!(truncate_for("abcdefghij", 6, true), "abcde…");
    assert_eq!(truncate_for("abcdefghij", 6, false), "abc...");
    assert_eq!(truncate_for("abcdefghij", 3, false), "...");
    assert_eq!(truncate_for("abcdefghij", 2, false), "..");
    assert_eq!(truncate_for("abcdefghij", 1, false), ".");
    assert_eq!(truncate_for("abc", 3, false), "abc");
    assert_eq!(truncate_for("abc", 0, false), "");
    assert_eq!(truncate_for("服务器生产环境", 5, false), "服...");

    let ascii_style = Style {
        color: false,
        unicode: false,
    };
    assert_eq!(
        ascii_style.truncate("long-hostname.example.com", 12),
        "long-host..."
    );
}
