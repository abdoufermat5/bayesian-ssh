//! Message severity inference and title/detail splitting helpers for workstation toasts.

use bssh_gui_core::events::ToastLevel;

pub(super) fn infer_toast_level(msg: &str) -> ToastLevel {
    let lower = msg.to_ascii_lowercase();
    if [
        "failed",
        "error",
        "denied",
        "cannot",
        "unable",
        "must be",
        "is required",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
    {
        ToastLevel::Error
    } else if ["exited", "warn", "not currently", "no matching", "locked"]
        .iter()
        .any(|needle| lower.contains(needle))
    {
        ToastLevel::Warning
    } else if [
        "connected",
        "saved",
        "copied",
        "approved",
        "reloaded",
        "opened",
        "injected",
        "exported",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
        || lower.contains("approved")
    {
        ToastLevel::Success
    } else {
        ToastLevel::Info
    }
}

pub(super) fn split_title_detail(raw: &str) -> (String, Option<String>) {
    if let Some((head, tail)) = raw.split_once(": ") {
        let head = head.trim();
        let tail = tail.trim();
        if !head.is_empty() && !tail.is_empty() && head.len() <= 56 {
            return (head.to_string(), Some(truncate_detail(tail, 140)));
        }
    }
    if let Some((head, tail)) = raw.split_once(" · ") {
        let head = head.trim();
        let tail = tail.trim();
        if !head.is_empty() && !tail.is_empty() && head.len() <= 48 {
            return (head.to_string(), Some(truncate_detail(tail, 140)));
        }
    }
    (truncate_detail(raw, 120), None)
}

fn truncate_detail(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        text.to_string()
    } else {
        let clipped: String = text.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{clipped}…")
    }
}
