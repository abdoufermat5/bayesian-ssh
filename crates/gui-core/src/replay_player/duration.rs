use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

/// Maximum plausible single recording duration (30 days); rejects epoch-timestamp corruption.
const MAX_SANE_DURATION_SECS: f64 = 30.0 * 86_400.0;
/// Maximum plausible forward timestamp jump between consecutive events (24 hours).
const MAX_SANE_EVENT_DELTA_SECS: f64 = 86_400.0;

fn sanitize_duration(secs: f64) -> Option<f64> {
    (secs.is_finite() && (0.0..=MAX_SANE_DURATION_SECS).contains(&secs)).then_some(secs)
}

pub(super) fn sanitize_event_timestamp(raw_ts: f64, current_max_ts: f64) -> Option<f64> {
    if !raw_ts.is_finite() || raw_ts < 0.0 || raw_ts > MAX_SANE_DURATION_SECS {
        return None;
    }
    if raw_ts > current_max_ts && (raw_ts - current_max_ts) > MAX_SANE_EVENT_DELTA_SECS {
        return None;
    }
    Some(raw_ts)
}

pub(super) fn extract_header_duration(content: &str) -> Option<f64> {
    let header_line = content.lines().find(|line| !line.trim().is_empty())?;
    let val: serde_json::Value = serde_json::from_str(header_line).ok()?;
    val.get("duration")
        .and_then(|v| v.as_f64())
        .and_then(sanitize_duration)
}

/// Probes an asciicast v2 `.cast` file on disk for its precise duration in seconds,
/// combining the optional header `"duration"` with the last valid event timestamp while
/// ignoring `NaN`, negative, or absurd outlier values.
pub fn probe_cast_duration(path: &Path) -> Option<f64> {
    let file = File::open(path).ok()?;
    let mut lines = BufReader::new(file).lines();
    let mut header_duration = 0.0_f64;
    let mut saw_header = false;
    let mut max_ts = 0.0_f64;

    for line in lines.by_ref().map_while(Result::ok) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !saw_header {
            saw_header = true;
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed)
                && let Some(dur) = val
                    .get("duration")
                    .and_then(|v| v.as_f64())
                    .and_then(sanitize_duration)
            {
                header_duration = dur;
            }
            continue;
        }
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed)
            && let Some(raw_ts) = val
                .as_array()
                .and_then(|arr| arr.first())
                .and_then(|v| v.as_f64())
            && let Some(valid_ts) = sanitize_event_timestamp(raw_ts, max_ts)
        {
            max_ts = max_ts.max(valid_ts);
        }
    }

    saw_header.then_some(max_ts.max(header_duration))
}
