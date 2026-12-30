//! Bounded scrollback ring buffer with OSC 7 (CWD) and OSC 133 (shell integration) tracking.
//!
//! Stores raw sequenced byte chunks so reattaching clients recover exact terminal
//! scrollback—including Sixel/Kitty graphics escapes—without losing context.

use crate::protocol::{ReplayChunk, now_millis};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::Arc;

/// Default scrollback memory budget per session (4 MiB).
pub const DEFAULT_RING_CAPACITY_BYTES: usize = 4 * 1024 * 1024;

/// Maximum trailing bytes retained across `push()` calls to catch split OSC sequences.
const MAX_OSC_CARRY_BYTES: usize = 4096;

/// Latest OSC 133 shell-integration command boundary marker observed in the stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Osc133Marker {
    PromptStart,
    CommandStart,
    CommandExecuted,
    CommandFinished { exit_code: Option<i32> },
}

impl Osc133Marker {
    /// Compact human-readable marker label (e.g. `"A"`, `"B"`, `"C"`, `"D;0"`).
    pub fn as_label(&self) -> String {
        match self {
            Self::PromptStart => "A".to_string(),
            Self::CommandStart => "B".to_string(),
            Self::CommandExecuted => "C".to_string(),
            Self::CommandFinished { exit_code: Some(c) } => format!("D;{c}"),
            Self::CommandFinished { exit_code: None } => "D".to_string(),
        }
    }
}

/// Byte-budgeted ring buffer of sequenced [`ReplayChunk`] entries.
#[derive(Debug, Clone)]
pub struct ScrollbackRing {
    chunks: VecDeque<ReplayChunk>,
    capacity_bytes: usize,
    total_bytes: usize,
    next_seq: u64,
    last_cwd: Option<String>,
    last_osc133: Option<Osc133Marker>,
    osc_carry: Vec<u8>,
}

impl Default for ScrollbackRing {
    fn default() -> Self {
        Self::with_default_capacity()
    }
}

impl ScrollbackRing {
    /// Create a new ring buffer capped at `capacity_bytes`.
    pub fn new(capacity_bytes: usize) -> Self {
        Self {
            chunks: VecDeque::new(),
            capacity_bytes,
            total_bytes: 0,
            next_seq: 1,
            last_cwd: None,
            last_osc133: None,
            osc_carry: Vec::new(),
        }
    }

    /// Create a ring buffer with [`DEFAULT_RING_CAPACITY_BYTES`] (4 MiB).
    pub fn with_default_capacity() -> Self {
        Self::new(DEFAULT_RING_CAPACITY_BYTES)
    }

    /// Append a chunk, scan OSC 7/133 state, evict oldest chunks over budget, and return its seq.
    pub fn push(&mut self, data: impl Into<Arc<[u8]>>) -> u64 {
        let data: Arc<[u8]> = data.into();
        self.scan_osc_markers(&data);

        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);

        if self.capacity_bytes == 0 || data.is_empty() {
            return seq;
        }

        let data = if data.len() > self.capacity_bytes {
            let start = data.len() - self.capacity_bytes;
            Arc::from(&data[start..])
        } else {
            data
        };

        while self.total_bytes.saturating_add(data.len()) > self.capacity_bytes {
            let Some(oldest) = self.chunks.pop_front() else {
                break;
            };
            self.total_bytes = self.total_bytes.saturating_sub(oldest.data.len());
        }

        self.total_bytes = self.total_bytes.saturating_add(data.len());
        self.chunks.push_back(ReplayChunk {
            seq,
            timestamp_ms: now_millis(),
            data,
        });
        seq
    }

    /// Return all retained chunks strictly newer than `last_seen_seq`.
    pub fn since(&self, last_seen_seq: u64) -> Vec<ReplayChunk> {
        self.chunks
            .iter()
            .filter(|chunk| chunk.seq > last_seen_seq)
            .cloned()
            .collect()
    }

    /// Current byte count stored across all retained chunks.
    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    /// Configured maximum byte budget.
    pub fn capacity_bytes(&self) -> usize {
        self.capacity_bytes
    }

    /// Latest assigned sequence number (`0` before any chunk is pushed).
    pub fn latest_seq(&self) -> u64 {
        self.next_seq.saturating_sub(1)
    }

    /// Latest working directory extracted from OSC 7, if seen.
    pub fn last_cwd(&self) -> Option<&str> {
        self.last_cwd.as_deref()
    }

    /// Latest OSC 133 command marker extracted from output, if seen.
    pub fn last_osc133(&self) -> Option<&Osc133Marker> {
        self.last_osc133.as_ref()
    }

    /// Number of retained chunks.
    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    /// True if no chunks are currently retained.
    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    /// Scan incoming bytes (joined with any trailing partial OSC sequence) for OSC 7 and OSC 133.
    fn scan_osc_markers(&mut self, incoming: &[u8]) {
        if incoming.is_empty() {
            return;
        }
        // Fast path: no buffered partial OSC and no ESC byte in the incoming chunk.
        if self.osc_carry.is_empty() && !incoming.contains(&0x1b) {
            return;
        }

        let buf: Cow<'_, [u8]> = if self.osc_carry.is_empty() {
            Cow::Borrowed(incoming)
        } else {
            let mut combined = Vec::with_capacity(self.osc_carry.len() + incoming.len());
            combined.extend_from_slice(&self.osc_carry);
            combined.extend_from_slice(incoming);
            Cow::Owned(combined)
        };

        let mut i = 0;
        let mut trailing_osc_start: Option<usize> = None;

        while i + 1 < buf.len() {
            if buf[i] == 0x1b && buf[i + 1] == b']' {
                let body_start = i + 2;
                let Some((body_end, next_i)) = find_osc_terminator(&buf, body_start) else {
                    trailing_osc_start = Some(i);
                    break;
                };
                self.parse_osc_body(&buf[body_start..body_end]);
                i = next_i;
            } else {
                i += 1;
            }
        }

        self.osc_carry.clear();
        if let Some(start) = trailing_osc_start {
            let tail = &buf[start..];
            if tail.len() <= MAX_OSC_CARRY_BYTES {
                self.osc_carry.extend_from_slice(tail);
            }
        } else if buf.last() == Some(&0x1b) {
            self.osc_carry.push(0x1b);
        }
    }

    fn parse_osc_body(&mut self, body: &[u8]) {
        if let Some(rest) = body.strip_prefix(b"7;") {
            if let Some(cwd) = parse_osc7_cwd(rest) {
                self.last_cwd = Some(cwd);
            }
        } else if let Some(rest) = body.strip_prefix(b"133;")
            && let Some(marker) = parse_osc133(rest)
        {
            self.last_osc133 = Some(marker);
        }
    }
}

/// Locate the end of an OSC body terminated by BEL (`0x07`) or ST (`ESC \`).
fn find_osc_terminator(buf: &[u8], start: usize) -> Option<(usize, usize)> {
    let mut j = start;
    while j < buf.len() {
        if buf[j] == 0x07 {
            return Some((j, j + 1));
        }
        if buf[j] == 0x1b && j + 1 < buf.len() && buf[j + 1] == b'\\' {
            return Some((j, j + 2));
        }
        j += 1;
    }
    None
}

/// Extract a path from an OSC 7 payload (e.g. `file://host/home/user` or raw `/home/user`).
fn parse_osc7_cwd(payload: &[u8]) -> Option<String> {
    let s = String::from_utf8_lossy(payload);
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(after_scheme) = trimmed.strip_prefix("file://") {
        // Skip hostname up to the first '/'.
        let slash = after_scheme.find('/')?;
        let path = &after_scheme[slash..];
        if !path.is_empty() {
            return Some(path.to_string());
        }
        return None;
    }
    Some(trimmed.to_string())
}

/// Parse an OSC 133 marker body (after `133;`).
fn parse_osc133(payload: &[u8]) -> Option<Osc133Marker> {
    let s = String::from_utf8_lossy(payload);
    let mut parts = s.trim().split(';');
    let code = parts.next()?;
    match code {
        "A" => Some(Osc133Marker::PromptStart),
        "B" => Some(Osc133Marker::CommandStart),
        "C" => Some(Osc133Marker::CommandExecuted),
        "D" => {
            let exit_code = parts.next().and_then(|v| v.parse::<i32>().ok());
            Some(Osc133Marker::CommandFinished { exit_code })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequence_monotonicity_and_delta_replay() {
        let mut ring = ScrollbackRing::new(1024);
        assert_eq!(ring.latest_seq(), 0);

        let s1 = ring.push(b"alpha".to_vec());
        let s2 = ring.push(b"beta".to_vec());
        let s3 = ring.push(b"gamma".to_vec());
        assert_eq!((s1, s2, s3), (1, 2, 3));
        assert_eq!(ring.latest_seq(), 3);
        assert_eq!(ring.total_bytes(), 14);

        let all = ring.since(0);
        assert_eq!(all.len(), 3);

        let delta = ring.since(1);
        assert_eq!(delta.iter().map(|c| c.seq).collect::<Vec<_>>(), vec![2, 3]);
        assert_eq!(delta[0].data.as_ref(), b"beta");
        assert_eq!(delta[1].data.as_ref(), b"gamma");

        assert!(ring.since(3).is_empty());
        assert!(ring.since(99).is_empty());
    }

    #[test]
    fn evicts_oldest_chunks_at_byte_cap() {
        let mut ring = ScrollbackRing::new(10);
        let s1 = ring.push(b"1234".to_vec());
        let s2 = ring.push(b"5678".to_vec());
        let s3 = ring.push(b"90ab".to_vec());

        assert_eq!((s1, s2, s3), (1, 2, 3));
        assert!(ring.total_bytes() <= 10);
        assert_eq!(ring.total_bytes(), 8);

        let kept = ring.since(0);
        assert_eq!(kept.iter().map(|c| c.seq).collect::<Vec<_>>(), vec![2, 3]);
    }

    #[test]
    fn truncates_oversized_single_chunk_to_capacity() {
        let mut ring = ScrollbackRing::new(5);
        let seq = ring.push(b"0123456789".to_vec());
        assert_eq!(seq, 1);
        assert_eq!(ring.total_bytes(), 5);
        assert_eq!(ring.since(0)[0].data.as_ref(), b"56789");
    }

    #[test]
    fn tracks_osc7_and_osc133_including_split_sequences() {
        let mut ring = ScrollbackRing::new(4096);

        // OSC 7 with BEL split across two chunks.
        ring.push(b"prompt \x1b]7;file://web01".to_vec());
        assert_eq!(ring.last_cwd(), None);
        ring.push(b"/var/log/nginx\x07$ ".to_vec());
        assert_eq!(ring.last_cwd(), Some("/var/log/nginx"));

        // OSC 7 with ST terminator.
        ring.push(b"\x1b]7;file://web01/etc/systemd\x1b\\".to_vec());
        assert_eq!(ring.last_cwd(), Some("/etc/systemd"));

        // OSC 133 command markers.
        ring.push(b"\x1b]133;A\x07".to_vec());
        assert_eq!(ring.last_osc133(), Some(&Osc133Marker::PromptStart));

        ring.push(b"\x1b]133;C\x07".to_vec());
        assert_eq!(ring.last_osc133(), Some(&Osc133Marker::CommandExecuted));

        ring.push(b"\x1b]133;D;127\x1b\\".to_vec());
        assert_eq!(
            ring.last_osc133(),
            Some(&Osc133Marker::CommandFinished {
                exit_code: Some(127)
            })
        );
        assert_eq!(ring.last_osc133().unwrap().as_label(), "D;127");
    }
}
