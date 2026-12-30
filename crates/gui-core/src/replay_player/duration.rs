use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use bayesian_ssh::services::ai::synthesis::strip_ansi_escapes;

/// Maximum plausible single recording duration (30 days); rejects epoch-timestamp corruption.
const MAX_SANE_DURATION_SECS: f64 = 30.0 * 86_400.0;
/// Maximum plausible forward timestamp jump between consecutive events (24 hours).
const MAX_SANE_EVENT_DELTA_SECS: f64 = 86_400.0;
/// Head chunk read for asciicast v2 header + preview extraction (64 KiB).
const HEAD_PROBE_BYTES: u64 = 64 * 1024;
/// Tail chunk sought from EOF to read the final valid asciicast event timestamp (8 KiB).
const TAIL_PROBE_BYTES: u64 = 8 * 1024;
/// Maximum preview lines cached per `.cast` file.
const MAX_CACHED_PREVIEW_LINES: usize = 16;
/// Upper bound on cached `.cast` metadata entries to keep memory bounded.
const MAX_PROBE_CACHE_ENTRIES: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CastCacheKey {
    path: PathBuf,
    len: u64,
    mtime_nanos: Option<u128>,
}

#[derive(Debug, Clone)]
pub(crate) struct CastProbe {
    pub title: Option<String>,
    pub timestamp: i64,
    pub header_duration: f64,
    pub max_elapsed: f64,
    pub preview_lines: Vec<String>,
    pub saw_header: bool,
}

impl CastProbe {
    pub(crate) fn duration_secs(&self) -> f64 {
        self.max_elapsed.max(self.header_duration)
    }
}

struct BoundedProbeCache {
    map: HashMap<CastCacheKey, CastProbe>,
    order: VecDeque<CastCacheKey>,
}

impl BoundedProbeCache {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn get(&self, key: &CastCacheKey) -> Option<CastProbe> {
        self.map.get(key).cloned()
    }

    fn insert(&mut self, key: CastCacheKey, val: CastProbe) {
        if let Some(slot) = self.map.get_mut(&key) {
            *slot = val;
            return;
        }
        while self.map.len() >= MAX_PROBE_CACHE_ENTRIES {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.map.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.map.insert(key, val);
    }
}

fn probe_cache() -> &'static Mutex<BoundedProbeCache> {
    static CACHE: OnceLock<Mutex<BoundedProbeCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(BoundedProbeCache::new()))
}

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

fn parse_event_timestamp(line: &str) -> Option<f64> {
    let val: serde_json::Value = serde_json::from_str(line).ok()?;
    val.as_array()?.first()?.as_f64()
}

fn collect_preview_from_event(
    items: &[serde_json::Value],
    preview_lines: &mut Vec<String>,
    max_lines: usize,
) {
    if preview_lines.len() >= max_lines || items.len() != 3 || items[1].as_str() != Some("o") {
        return;
    }
    let Some(data) = items[2].as_str() else {
        return;
    };
    let stripped = strip_ansi_escapes(data);
    for chunk in stripped.lines() {
        let trimmed = chunk.trim();
        if trimmed.is_empty() {
            continue;
        }
        preview_lines.push(trimmed.to_string());
        if preview_lines.len() >= max_lines {
            break;
        }
    }
}

fn scan_full_max_elapsed(file: &mut File) -> f64 {
    if file.seek(SeekFrom::Start(0)).is_err() {
        return 0.0;
    }
    let mut saw_header = false;
    let mut max_ts = 0.0_f64;
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !saw_header {
            saw_header = true;
            continue;
        }
        if let Some(raw_ts) = parse_event_timestamp(trimmed)
            && let Some(valid_ts) = sanitize_event_timestamp(raw_ts, max_ts)
        {
            max_ts = max_ts.max(valid_ts);
        }
    }
    max_ts
}

fn probe_cast_uncached(file: &mut File, file_len: u64) -> CastProbe {
    let mut head_bytes = Vec::with_capacity(file_len.min(HEAD_PROBE_BYTES) as usize);
    let _ = file
        .by_ref()
        .take(HEAD_PROBE_BYTES)
        .read_to_end(&mut head_bytes);

    let head_full = String::from_utf8_lossy(&head_bytes);
    let head_slice = if file_len > HEAD_PROBE_BYTES {
        match head_full.rfind('\n') {
            Some(pos) => &head_full[..pos],
            None => head_full.as_ref(),
        }
    } else {
        head_full.as_ref()
    };

    let mut saw_header = false;
    let mut title = None;
    let mut timestamp = 0i64;
    let mut header_duration = 0.0_f64;
    let mut head_max_ts = 0.0_f64;
    let mut preview_lines = Vec::new();

    for line in head_slice.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !saw_header {
            saw_header = true;
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
                if let Some(t) = val
                    .get("title")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    title = Some(t.to_string());
                }
                if let Some(ts) = val.get("timestamp").and_then(|v| v.as_i64()) {
                    timestamp = ts;
                }
                if let Some(dur) = val
                    .get("duration")
                    .and_then(|v| v.as_f64())
                    .and_then(sanitize_duration)
                {
                    header_duration = dur;
                }
            }
            continue;
        }

        if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed)
            && let Some(items) = val.as_array()
        {
            if let Some(raw_ts) = items.first().and_then(|v| v.as_f64())
                && let Some(valid_ts) = sanitize_event_timestamp(raw_ts, head_max_ts)
            {
                head_max_ts = head_max_ts.max(valid_ts);
            }
            collect_preview_from_event(items, &mut preview_lines, MAX_CACHED_PREVIEW_LINES);
        }
    }

    let max_elapsed = if file_len <= HEAD_PROBE_BYTES {
        head_max_ts
    } else {
        let tail_start = file_len.saturating_sub(TAIL_PROBE_BYTES);
        let mut tail_bytes = Vec::with_capacity((file_len - tail_start) as usize);
        let tail_ok = file.seek(SeekFrom::Start(tail_start)).is_ok()
            && file.read_to_end(&mut tail_bytes).is_ok();

        let mut tail_found_valid = false;
        let mut tail_needs_fallback = !tail_ok;
        let mut tail_max = head_max_ts;

        if tail_ok {
            let tail_str = String::from_utf8_lossy(&tail_bytes);
            let complete_tail = if tail_start > 0 {
                match tail_str.find('\n') {
                    Some(pos) => &tail_str[pos + 1..],
                    None => "",
                }
            } else {
                tail_str.as_ref()
            };

            for line in complete_tail.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Some(raw_ts) = parse_event_timestamp(trimmed) else {
                    continue;
                };
                if !raw_ts.is_finite() || raw_ts < 0.0 || raw_ts > MAX_SANE_DURATION_SECS {
                    continue;
                }
                if raw_ts > head_max_ts + MAX_SANE_EVENT_DELTA_SECS {
                    tail_needs_fallback = true;
                    break;
                }
                tail_found_valid = true;
                tail_max = tail_max.max(raw_ts);
            }
        }

        if tail_found_valid && !tail_needs_fallback {
            tail_max
        } else {
            scan_full_max_elapsed(file)
        }
    };

    CastProbe {
        title,
        timestamp,
        header_duration,
        max_elapsed,
        preview_lines,
        saw_header,
    }
}

/// Probes an asciicast v2 `.cast` file using a fast head+seek-tail read backed by a bounded
/// `(path, len, mtime)` cache, falling back to a streaming scan only when the tail contains
/// no complete event line or an ambiguous timestamp jump.
pub(crate) fn probe_cast_file(path: &Path) -> Option<CastProbe> {
    let mut file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    let len = meta.len();
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos());
    let key = CastCacheKey {
        path: path.to_path_buf(),
        len,
        mtime_nanos,
    };

    if let Some(cached) = probe_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&key)
    {
        return Some(cached);
    }

    let probed = probe_cast_uncached(&mut file, len);
    probe_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(key, probed.clone());
    Some(probed)
}

/// Probes an asciicast v2 `.cast` file on disk for its precise duration in seconds,
/// combining the optional header `"duration"` with the last valid event timestamp while
/// ignoring `NaN`, negative, or absurd outlier values.
pub fn probe_cast_duration(path: &Path) -> Option<f64> {
    let probe = probe_cast_file(path)?;
    probe.saw_header.then(|| probe.duration_secs())
}

#[cfg(test)]
pub(super) fn probe_cast_duration_full_scan(path: &Path) -> Option<f64> {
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
        if let Some(raw_ts) = parse_event_timestamp(trimmed)
            && let Some(valid_ts) = sanitize_event_timestamp(raw_ts, max_ts)
        {
            max_ts = max_ts.max(valid_ts);
        }
    }

    saw_header.then_some(max_ts.max(header_duration))
}

#[cfg(test)]
pub(super) fn probe_cast_duration_uncached(path: &Path) -> Option<f64> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let probe = probe_cast_uncached(&mut file, len);
    probe.saw_header.then(|| probe.duration_secs())
}
