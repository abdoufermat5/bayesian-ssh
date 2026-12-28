use super::*;

#[test]
fn truncate_display_is_width_safe() {
    assert_eq!(truncate_display("short", 10), "short");
    assert_eq!(truncate_display("abcdef", 4), "abc…");
    // Multi-byte and wide CJK chars fit within column width without panicking.
    assert_eq!(truncate_display("éééééé", 4), "ééé…");
    assert_eq!(truncate_display("服务器生产环境", 3), "服…");
    assert_eq!(truncate_display("服务器生产环境", 5), "服务…");
}

#[test]
fn format_elapsed_buckets() {
    assert_eq!(format_elapsed(chrono::Duration::seconds(42)), "42s");
    assert_eq!(format_elapsed(chrono::Duration::seconds(185)), "3m 5s");
    assert_eq!(format_elapsed(chrono::Duration::seconds(7800)), "2h 10m");
}
